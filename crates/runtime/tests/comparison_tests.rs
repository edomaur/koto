mod comparisons {
    use koto_bytecode::{CompilerSettings, ModuleLoader};
    use koto_runtime::{ErrorKind, Result, prelude::*};
    use std::{
        thread,
        time::{Duration, Instant},
    };
    use test_case::test_case;

    fn run_with_settings(script: &str, settings: KotoVmSettings) -> Result<KValue> {
        let chunk = ModuleLoader::default()
            .compile_script(script, None, CompilerSettings::default())
            .unwrap_or_else(|error| panic!("Error while compiling script: {error}\n{script}"));
        KotoVm::with_settings(settings).run(chunk)
    }

    fn run(script: &str) -> Result<KValue> {
        run_with_settings(script, KotoVmSettings::default())
    }

    #[track_caller]
    fn check(script: &str, expected: bool) {
        match run(script) {
            Ok(KValue::Bool(result)) => assert_eq!(result, expected, "{script}"),
            Ok(other) => panic!("Unexpected result: {}\n{script}", other.type_as_string()),
            Err(error) => panic!("Unexpected error: {error}\n{script}"),
        }
    }

    #[track_caller]
    fn check_error(script: &str, expected: &str) {
        match run(script) {
            Ok(_) => panic!("Expected an error\n{script}"),
            Err(error) => assert!(error.to_string().contains(expected), "{error}\n{script}"),
        }
    }

    #[test_case("[x]"; "lists")]
    #[test_case("(0, x)"; "tuples")]
    #[test_case("{a: x}"; "maps")]
    #[test_case("make_captures x"; "function captures")]
    fn nested_values(nest: &str) {
        let script = |innermost: i64, op: &str| {
            format!(
                "
make_captures = |x| || x
nested = |x|
  for _ in 0..1000
    # {{a: x}} would refer to itself when it's assigned to x
    next = {nest}
    x = next
  x
(nested 1) {op} (nested {innermost})
"
            )
        };
        let cases = [
            (script(1, "=="), true),
            (script(2, "=="), false),
            (script(1, "!="), false),
            (script(2, "!="), true),
        ];
        // The values are compared recursively, which needs more than the default size in debug builds
        thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn(|| {
                for (script, expected) in cases {
                    check(&script, expected);
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }

    // There are 2^60 paths through each of these values, so comparing them would take a lifetime
    #[test_case("[x, x]", "x == y"; "lists")]
    #[test_case("[x, x]", "x != y"; "lists not equal")]
    #[test_case("(x, x)", "x == y"; "tuples")]
    #[test_case("{a: x, b: x}", "x == y"; "maps")]
    #[test_case("make_captures x", "x == y"; "function captures")]
    #[test_case("[x, x]", "[1, x].contains y"; "in a list")]
    #[test_case("[x, x]", "[[1, x]] == [[1, y]]"; "further inside")]
    fn heeds_the_execution_limit(nest: &str, comparison: &str) {
        let limit = Duration::from_millis(20);
        let script = format!(
            "
make_captures = |x|
  z = x
  || x, z
shared = ||
  x = 1
  for _ in 0..60
    next = {nest}
    x = next
  x
x = shared()
y = shared()
try
  {comparison}
catch _
  'caught'
"
        );
        let settings = KotoVmSettings {
            execution_limit: Some(limit),
            ..Default::default()
        };
        let started = Instant::now();
        match run_with_settings(&script, settings) {
            Err(error) => assert!(matches!(error.error, ErrorKind::Timeout(_)), "{error}"),
            Ok(_) => panic!("Script didn't time out as expected"),
        }
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test_case("m.insert x, 1"; "insert")]
    #[test_case("m.get x"; "get")]
    #[test_case("m.contains_key x"; "contains_key")]
    #[test_case("m.remove x"; "remove")]
    #[test_case("koto.hash x"; "hash")]
    #[test_case("((x, 1),).to_map()"; "to_map")]
    fn keys_have_a_maximum_size(operation: &str) {
        let script = |nest: &str| format!("m = {{}}\nx = 1\n{nest}\n{operation}\n");
        check_error(
            &script("for _ in 0..60\n  x = (x, x)"),
            "too large to be hashed",
        );
        check_error(&script("x = (0..100001).to_tuple()"), "too large");
        check_error(&script("for _ in 0..65\n  x = (x,)"), "nested too deeply");
        // The largest ones that are allowed
        for nest in [
            "x = (0..100000).to_tuple()",
            "for _ in 0..64\n  x = (x,)",
            "x = (0..49999).to_tuple()\nx = (x, x)",
        ] {
            if let Err(error) = run(&script(nest)) {
                panic!("Unexpected error: {error}\n{nest}");
            }
        }
    }

    #[test]
    fn a_function_can_modify_what_is_being_compared() {
        let script = |make: &str, modify: &str| {
            format!(
                "
x = {make}
y = {make}
o =
  @==: |other|
    {modify}
    true
x.insert 'o', o
y.insert 'o', o
x.insert 'z', 1
y.insert 'z', 1
x == y
"
            )
        };
        check(&script("{}", "x.insert 'new', 1"), true);
        check(&script("{}", "x.clear()"), false);
        check(&script("{}", "y.clear()"), false);

        let script = |modify: &str| {
            format!(
                "
x = []
y = []
o =
  @==: |other|
    {modify}
    true
x.push o
x.push 1
y.push o
y.push 1
x == y
"
            )
        };
        check(&script("x.push 1"), true);
        check(&script("x.clear()"), false);
        check(&script("y.clear()"), false);
    }

    #[test]
    fn errors_do_not_use_up_registers() {
        check(
            "
o =
  @==: |other| throw 'no'
  @+: |other| throw 'no'
  @negate: || throw 'no'
caught = 0
for _ in 0..500
  try
    x = [o] == [o]
  catch error
    # Not an error about registers
    if error == 'no'
      caught += 1
  try
    [o, o].contains o
  catch error
    # Not an error about registers
    if error == 'no'
      caught += 1
  try
    x = o + 1
  catch error
    # Not an error about registers
    if error == 'no'
      caught += 1
caught == 1500
",
            true,
        );
    }

    #[test_case("x + 1"; "add")]
    #[test_case("1 + x"; "add rhs")]
    #[test_case("x - 1"; "subtract")]
    #[test_case("x * 1"; "multiply")]
    #[test_case("x / 1"; "divide")]
    #[test_case("x % 1"; "remainder")]
    #[test_case("x ^ 1"; "power")]
    #[test_case("x < 1"; "less")]
    #[test_case("x >= 1"; "greater or equal, from less")]
    #[test_case("x == 1"; "equal")]
    #[test_case("x != 1"; "not equal, from equal")]
    #[test_case("-x"; "negate")]
    #[test_case("size x"; "size")]
    #[test_case("x[0]"; "index")]
    #[test_case("x 1"; "call")]
    #[test_case("'{x}'"; "display")]
    #[test_case("[x] == [x]"; "equal in lists")]
    #[test_case("[x, x].sum(x)"; "sum")]
    #[test_case("(for _ in y() then 1)"; "next")]
    fn overridden_operators_do_not_use_up_registers(operation: &str) {
        let operation = match operation.strip_prefix("(for") {
            Some(_) => "\n    for _ in y\n      1",
            None => operation,
        };
        check(
            &format!(
                "
x =
  @+: |other| 1
  @r+: |other| 1
  @-: |other| 1
  @*: |other| 1
  @/: |other| 1
  @%: |other| 1
  @^: |other| 1
  @<: |other| true
  @==: |other| true
  @negate: || 1
  @size: || 1
  @index: |i| 1
  @call: |n| 1
  @display: || 'x'
n = 0
y =
  @next: ||
    n += 1
    null
for i in 0..500
  r = {operation}
true
"
            ),
            true,
        );
    }

    #[test]
    fn a_full_frame_is_not_a_panic() {
        for count in 200..256 {
            for operation in [
                "[[1]] == [[1]]",
                "[1, 2].contains 2",
                "[1, 2].sum() == 3",
                "size('{[1]}') == 3",
                "[2, 1].sort(|n| -n) == [2, 1]",
            ] {
                let mut script = String::from("f = ||\n");
                for i in 0..count {
                    script += &format!("  x{i} = {i}\n");
                }
                script += &format!("  {operation}\nf()\n");
                // Too many registers are found by the compiler, or by the runtime
                let Ok(chunk) = ModuleLoader::default().compile_script(
                    script.as_str(),
                    None,
                    CompilerSettings::default(),
                ) else {
                    continue;
                };
                match KotoVm::default().run(chunk) {
                    Ok(KValue::Bool(true)) => {}
                    Ok(_) => panic!("Wrong result with {count} variables: {operation}"),
                    Err(error) => assert!(
                        error.to_string().contains("register stack"),
                        "{count} variables, {operation}: {error}"
                    ),
                }
            }
        }
    }
}
