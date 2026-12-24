mod stack_limit {
    use koto::{Error, prelude::*};
    use std::thread;
    use test_case::test_case;

    // The default size for threads that are spawned by Rust, and half of it
    const STACK_SIZE: usize = 2 * 1024 * 1024;
    const LIMIT: usize = STACK_SIZE / 2;

    // Creating nested iterators takes time that grows with the square of the depth, so this isn't larger
    const DEPTHS: &[usize] = &[10, 30, 100, 300, 1_000, 5_000];

    // Runs scripts with increasing depths. Each has to succeed, or reach the limit, and once the limit was
    // reached it has to be reached by all that follow.
    //
    // Not every script needs more of the stack with each level, so it has to be reached only if
    // `always_deep` is true.
    fn check(
        script: impl Fn(usize) -> String + Send + 'static,
        always_deep: bool,
        reached: fn(&Error) -> bool,
    ) {
        thread::Builder::new()
            .stack_size(STACK_SIZE)
            .spawn(move || {
                let mut has_been_reached = false;
                for depth in DEPTHS {
                    let mut koto =
                        Koto::with_settings(KotoSettings::default().with_stack_limit(LIMIT));
                    match koto.compile_and_run(script(*depth).as_str()) {
                        Ok(_) => assert!(!has_been_reached, "{depth} levels should be too many"),
                        Err(error) => {
                            assert!(reached(&error), "{depth} levels: {error}");
                            has_been_reached = true;
                        }
                    }
                    // It's still possible to use the runtime
                    if let Err(error) = koto.compile_and_run("[[1]] == [[1]]") {
                        panic!("Unexpected error after {depth} levels: {error}");
                    }
                }
                assert!(has_been_reached || !always_deep, "{}", script(10));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    // DEPTH is replaced
    #[test_case("x = nested()\ny = '{x}'"; "display")]
    #[test_case("x = nested()\ny = koto.deep_copy x"; "deep_copy")]
    #[test_case("y = nested()\ny == nested()"; "equal")]
    #[test_case("y = nested()\ny != nested()"; "not equal")]
    #[test_case("x = nested()\n[1, x].contains nested()"; "contains")]
    #[test_case("a = [1]\nb = [1]\na.push b\nb.push a\nif DEPTH > 1000 then a == b"; "lists that contain each other")]
    #[test_case("a = [1]\nb = [1]\na.push b\nb.push a\nif DEPTH > 1000 then koto.deep_copy a"; "copying lists that contain each other")]
    #[test_case("f = |n| if n > 0 then [n].each(|m| f m - 1).to_list()\nf DEPTH"; "each")]
    #[test_case("f = |n| if n > 0 then [n].fold 0, |_, m| f m - 1\nf DEPTH"; "fold")]
    #[test_case("f = |n| if n > 0 then [n].sort |m| f(n - 1) or 1\nf DEPTH"; "sort")]
    #[test_case("f = |n| if n > 0 then [n].transform |m| f m - 1\nf DEPTH"; "transform")]
    #[test_case("f = |n| if n > 0 then {a: n}.update 'a', |m| f m - 1\nf DEPTH"; "update")]
    #[test_case("
make = |n|
  @+: |_| if n > 0 then make(n - 1) + 1
  @-: |_| if n > 0 then -make(n - 1)
  @negate: || if n > 0 then make(n - 1) - 1
  @display: || if n > 0 then '{make(n - 1)}' else ''
  @size: || if n > 0 then size make(n - 1) else 0
  @==: |_| if n > 0 then make(n - 1) == 1 else true
  @<: |_| if n > 0 then make(n - 1) < 1 else true
  @index: |_| if n > 0 then make(n - 1)[0]
  @next: ||
    if n > 0
      for _ in make(n - 1)
        ()
    null
x = make DEPTH
OPERATION"; "operators")]
    #[test_case("
f = |n|
  if n > 0
    for x in f(n - 1)
      yield x
  yield 1
f(DEPTH).count()"; "generators")]
    #[test_case("
f = || 1
for _ in 0..DEPTH
  g = f
  f =
    @call: g
f()"; "call")]
    fn at_runtime(script: &'static str) {
        let operations: &[&str] = if script.contains("OPERATION") {
            &[
                "x + 1",
                "-x",
                "'{x}'",
                "size x",
                "x = x == 1",
                "x = x < 1",
                "x[0]",
                "for _ in x\n  ()",
            ]
        } else {
            &[""]
        };
        for operation in operations {
            // The runtime keeps the frames of these on the heap
            let always_deep = !(operation.starts_with("x = ") || *operation == "x[0]");
            check_at_runtime(script.replace("OPERATION", operation), always_deep);
        }
    }

    // Each level is an iterator that calls the one inside of it
    #[test_case("x.each |n| n"; "each")]
    #[test_case("x.keep |n| true"; "keep")]
    #[test_case("x.skip 0"; "skip")]
    #[test_case("x.take 5"; "take")]
    #[test_case("x.take |n| true"; "take while")]
    #[test_case("x.chain [1]"; "chain")]
    #[test_case("[1].chain x"; "chain second")]
    #[test_case("x.zip [1]"; "zip")]
    #[test_case("x.enumerate()"; "enumerate")]
    #[test_case("x.intersperse 0"; "intersperse")]
    #[test_case("x.intersperse || 0"; "intersperse with")]
    #[test_case("x.chunks 1"; "chunks")]
    #[test_case("x.windows 1"; "windows")]
    #[test_case("x.step 1"; "step")]
    #[test_case("x.cycle().take 1"; "cycle")]
    #[test_case("[x].flatten()"; "flatten")]
    #[test_case("x.peekable()"; "peekable")]
    #[test_case("generate x"; "generator")]
    fn nested_iterators(adaptor: &'static str) {
        // These need more of the stack for each level, and take longer to create
        let levels = match adaptor {
            "x.peekable()" | "x.cycle().take 1" => "(DEPTH / 2)",
            _ => "DEPTH",
        };
        // Copies aren't checked with adaptors that can't be copied
        for operation in [
            "x.count()",
            "x.to_list()",
            "x.next()",
            "for _ in x\n  ()",
            "try\n  koto.copy(x).count()\ncatch e\n  x.count()",
            "try\n  x.reversed().count()\ncatch e\n  x.count()",
        ] {
            let script = format!(
                "
generate = |x|
  for n in x
    yield n
x = [1].iter()
for _ in 0..{levels}
  x = {adaptor}
{operation}"
            );
            // The outputs that come first might need only some of the levels
            check_at_runtime(script, operation == "x.count()");
        }
    }

    fn check_at_runtime(script: String, always_deep: bool) {
        // Neither can be caught
        let caught = format!(
            "try\n  {}\ncatch _\n  'caught'",
            script.trim().replace('\n', "\n  ")
        );
        for script in [script, caught] {
            check(
                move |depth| {
                    let nested = "
nested = ||
  x = 1
  for _ in 0..DEPTH
    x = [x]
  x
";
                    format!("{nested}{script}").replace("DEPTH", &depth.to_string())
                },
                always_deep,
                |error| error.to_string().contains("the stack limit was reached"),
            );
        }
    }

    #[test_case("", "(", "1", ")"; "parentheses")]
    #[test_case("", "[", "1", "]"; "lists")]
    #[test_case("x = ", "{a: ", "1", "}"; "maps")]
    #[test_case("", "f(", "1", ")"; "calls")]
    #[test_case("", "x[", "0", "]"; "indices")]
    #[test_case("x = ", "|| ", "1", ""; "functions")]
    #[test_case("x = ", "'{", "1", "}'"; "strings")]
    #[test_case("f = |", "(", "x", ")| x"; "function arguments")]
    #[test_case("match 1\n  ", "(", "x", ") then x"; "match patterns")]
    #[test_case("", "{x: ", "y", "} = 1"; "map patterns")]
    #[test_case("", "x = ", "1", ""; "assignments")]
    #[test_case("", "throw ", "1", ""; "throw")]
    #[test_case("f = || ", "yield ", "1", ""; "yield expressions")]
    #[test_case("", "if true then ", "1", ""; "if expressions")]
    #[test_case("", "true and ", "true", ""; "logic")]
    #[test_case("", "true and not ", "true", ""; "not")]
    fn in_source_code(
        start: &'static str,
        open: &'static str,
        innermost: &'static str,
        end: &'static str,
    ) {
        // Only what comes first in the closing part is repeated
        let (close, end) = match end.chars().next() {
            Some(c) if ")]}".contains(c) => {
                let quoted = end.starts_with("}'");
                end.split_at(if quoted { 2 } else { 1 })
            }
            _ => ("", end),
        };
        check(
            move |depth| {
                // The code only needs to be compiled
                format!(
                    "if false\n  {start}{}{innermost}{}{end}",
                    open.repeat(depth),
                    close.repeat(depth)
                )
                .replace("\n  match 1\n  ", "\n  match 1\n    ")
            },
            true,
            |error| {
                let message = error.to_string();
                // Map patterns can't be nested, but the parser needs to get to the end to see that
                message.contains("unexpected type hint in unpacked map")
                    || message.contains("nested too deeply")
                    || message.contains("maximum number of registers")
            },
        );
    }

    #[test]
    fn blocks_in_source_code() {
        check(
            |depth| {
                // The size of the code grows with the square of the depth
                let depth = depth.min(3000);
                let mut script = String::new();
                for i in 0..depth {
                    script += &" ".repeat(i);
                    script += "if true\n";
                }
                script + &" ".repeat(depth) + "1"
            },
            true,
            |error| error.to_string().contains("nested too deeply"),
        );
    }

    #[test]
    fn direct_calls_and_base_maps_are_not_limited() {
        thread::Builder::new()
            .stack_size(STACK_SIZE)
            .spawn(|| {
                let settings = KotoSettings::default().with_stack_limit(LIMIT);
                let result = Koto::with_settings(settings).compile_and_run(
                    "
f = |n| if n == 0 then 0 else 1 + f n - 1
assert_eq (f 100000), 100000
x = {@type: 'X', a: 1}
for _ in 0..100000
  y = x
  x =
    @base: y
assert_eq (koto.type x), 'X'
assert_eq x.a, 1
",
                );
                if let Err(error) = result {
                    panic!("{error}");
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }

    // The limit is for what a run uses, wherever the stack is when it starts
    #[test]
    fn iterators_can_be_used_from_another_place() {
        fn deeper(levels: usize, f: &mut dyn FnMut()) {
            let space = std::hint::black_box([0_u8; 1024]);
            if levels == 0 {
                f();
            } else {
                deeper(levels - 1, f);
            }
            std::hint::black_box(space);
        }

        thread::Builder::new()
            .stack_size(8 * STACK_SIZE)
            .spawn(|| {
                let settings = KotoSettings::default().with_stack_limit(LIMIT);
                let mut koto = Koto::with_settings(settings);
                let mut run = |script: &str| {
                    let args = CompileArgs::new(script).export_top_level_ids(true);
                    koto.compile_and_run(args).map_err(|e| e.to_string())
                };
                let make = "
x = (0..1000).iter()
for _ in 0..5000
  x = x.skip 0
x.next()";
                // Close to the end of the stack, where there's enough space without a limit
                deeper(1500, &mut || {
                    assert!(run(make).unwrap_err().contains("stack limit"));
                });
                // The limit is far from the end here, but still the same size
                for _ in 0..40 {
                    assert!(run("x.next()").unwrap_err().contains("stack limit"));
                }
                // The other way round, the limit from before would be too strict
                run("y = (0..1000).iter()\nfor _ in 0..10\n  y = y.skip 0\ny.next()").unwrap();
                deeper(1500, &mut || {
                    for _ in 0..40 {
                        run("y.next()").unwrap();
                    }
                });
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn asking_for_the_direction_of_nested_iterators() {
        thread::Builder::new()
            .stack_size(STACK_SIZE)
            .spawn(|| {
                let settings = KotoSettings::default().with_stack_limit(LIMIT);
                let result = Koto::with_settings(settings).compile_and_run(
                    "
x = [1].iter()
for _ in 0..100000
  x = x.each |n| n
x.reversed()
",
                );
                assert!(result.is_err());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn values_can_be_displayed_after_a_run() {
        let settings = KotoSettings::default().with_stack_limit(LIMIT);
        let mut koto = Koto::with_settings(settings);
        let value = koto
            .compile_and_run("x = 1\nfor _ in 0..100000\n  x = [x]\nx")
            .unwrap();
        assert!(koto.value_to_string(value).is_err());
    }
}
