// Scripts that used to cause a panic, or that were compiled incorrectly
mod robustness {
    use koto_bytecode::{CompilerSettings, ModuleLoader};
    use koto_runtime::{ErrorKind, Result, prelude::*};
    use std::time::Duration;
    use test_case::test_case;

    fn run(script: &str) -> Result<KValue> {
        let chunk = ModuleLoader::default()
            .compile_script(script, None, CompilerSettings::default())
            .unwrap_or_else(|error| panic!("Error while compiling script: {error}\n{script}"));
        KotoVm::with_settings(KotoVmSettings {
            execution_limit: Some(Duration::from_millis(500)),
            ..Default::default()
        })
        .run(chunk)
    }

    // The result is compared after it was displayed
    #[track_caller]
    fn check(script: &str, expected: &str) {
        match run(&format!(
            "result = ||\n  {}\n'{{result()}}'",
            script.replace('\n', "\n  ")
        )) {
            Ok(KValue::Str(s)) => assert_eq!(s.as_str(), expected, "{script}"),
            Ok(other) => panic!("Unexpected result: {}\n{script}", other.type_as_string()),
            Err(error) => panic!("Unexpected error: {error}\n{script}"),
        }
    }

    // The script modifies `x` while the runtime is working with it
    #[test_case("x = [3, 1, 2]\nx.sort |n|\n  x.push n\n  n", "[1, 2, 3]"; "sort by key")]
    #[test_case("x = []\nx.extend [o(3), o(1)]\nx.sort()\nsize x", "2"; "sort")]
    #[test_case("x = [3, 1, 2]\nx.retain |n|\n  x.push n\n  n > 1", "[3, 2]"; "retain")]
    #[test_case("x = [3, 1, 2]\nx.retain |n|\n  x.clear()\n  true", "[]"; "retain cleared")]
    #[test_case("x = [5]\nx.insert 0, o(1)\nx.retain 5", "[5]"; "retain value")]
    #[test_case("x = [3, 1]\nx.transform |n|\n  x.push n\n  n * 2", "[6, 2, 3, 1]"; "transform")]
    #[test_case("x = [3, 1]\nx.transform |n|\n  x.clear()\n  n * 2", "[]"; "transform cleared")]
    #[test_case("x = []\nx.extend [o(1), o(2)]\nx.contains o(5)", "false"; "contains")]
    #[test_case("x = [1, 2]\nx.extend x.each |n| n + 5", "[1, 2, 6, 7]"; "extend with its iterator")]
    #[test_case("x = [1, 2]\nx.extend x", "[1, 2, 1, 2]"; "extend with itself")]
    #[test_case("x = [1, 2]\nx.swap x\nx", "[1, 2]"; "swap with itself")]
    #[test_case("x = [1]\nx.resize_with 3, ||\n  x.clear()\n  2", "[2]"; "resize_with")]
    #[test_case("x = []\nx.push o(1)\nx.push 1\n'{x}'", "[o]"; "display list")]
    #[test_case("x = {a: 1}\nx.extend x", "{a: 1}"; "extend map with itself")]
    #[test_case("x = {a: 1}\nx.extend x.each |(k, v)| (k + k, v)", "{a: 1, aa: 1}"; "extend map with its iterator")]
    #[test_case("x = {b: 1, a: 2}\nx.sort |k, v|\n  x.insert k + 'c', 2\n  -v", "{a: 2, b: 1}"; "sort map")]
    #[test_case("x = {}\nx.a = o(1)\nx.b = 1\n'{x}'", "{a: o}"; "display map")]
    #[test_case("x = {a: 1}\nx.update 'a', |n|\n  x.clear()\n  n + 1\nx", "{a: 2}"; "update")]
    fn values_can_be_modified_while_in_use(script: &str, expected: &str) {
        let make_o = "
o = |n|
  n: n
  @<: |other|
    x.clear()
    n < other.n
  @>: |other|
    x.push 1
    n > other.n
  @==: |other|
    x.push 7
    false
  @display: ||
    x.clear()
    'o'
"
        .trim();
        // `x` needs to be assigned before the functions can capture it
        let (make_x, script) = script.split_once('\n').unwrap();
        check(&format!("{make_x}\n{make_o}\n{script}"), expected);
    }

    // With the arc feature another thread could be using the iterator, so this waits forever
    #[cfg(feature = "rc")]
    #[test_case("m.it.next()"; "next")]
    #[test_case("m.it.to_list()"; "to_list")]
    #[test_case("koto.copy m.it"; "copy")]
    #[test_case("m.it.reversed().next()"; "reversed")]
    fn an_iterator_can_not_be_used_by_its_own_function(operation: &str) {
        let script = format!("m = {{}}\nm.it = (1, 2, 3).each |n| {operation}\nm.it.to_list()");
        assert!(run(&script).is_err());
    }

    #[test]
    fn sorting_with_an_inconsistent_order() {
        check(
            "
m = {n: 7}
o =
  @<: |_|
    m.n = (m.n * 7919 + 13) % 1009
    m.n % 3 == 0
  @>: |_|
    m.n = (m.n * 7919 + 13) % 1009
    m.n % 3 == 1
x = (0..500).each(|_| o).to_list()
size x.sort()"
                .trim(),
            "500",
        );
        // Numbers and strings can be keys, and there's no order between them
        check(
            "m = {}\nfor i in 0..300\n  m.insert (i * 7919) % 1009, i\n  m.insert '{(i * 31) % 97}', i\nsize m.sort()",
            "397",
        );
        // An order that's consistent is kept for equal values
        check(
            "(0..100).each(|n| ((n * 37) % 10, n)).to_list().sort(|(a, _)| a) == \
             (0..10).each(|a| (0..100).keep(|n| (n * 37) % 10 == a).each(|n| (a, n))).flatten().to_list()",
            "true",
        );
    }

    #[test_case("[3, 1, 2].sort()", "[1, 2, 3]"; "integers")]
    #[test_case("[2.5, -1.5, 0.0].sort()", "[-1.5, 0.0, 2.5]"; "floats")]
    #[test_case("[2, 0.5, 1].sort()", "[0.5, 1, 2]"; "mixed numbers")]
    #[test_case("['b', 'B', 'ab', ''].sort()", "['', 'B', 'ab', 'b']"; "strings")]
    #[test_case("['b', 'c', 'a'].sort |s| if s == 'a' then 9 else 1", "['b', 'c', 'a']"; "stable by key")]
    #[test_case("{b: 1, a: 2}.sort()", "{a: 2, b: 1}"; "map")]
    #[test_case("{b: 1, a: 2, c: 0}.sort |_, v| v", "{c: 0, b: 1, a: 2}"; "map by key")]
    #[test_case("[].sort()", "[]"; "empty")]
    fn sorting(script: &str, expected: &str) {
        check(script, expected);
    }

    #[test]
    fn a_failed_sort_changes_nothing() {
        check(
            "x = [3, 'a', 1]\ntry\n  x.sort()\ncatch _\n  null\nx",
            "[3, 'a', 1]",
        );
    }

    #[test_case("x = 2\nx %= 0\nx", "NaN"; "remainder assign")]
    #[test_case("2 % 0", "NaN"; "remainder")]
    #[test_case("1.shift_left 64", "0"; "shift left")]
    #[test_case("1.shift_left 63", "-9223372036854775808"; "shift left furthest")]
    #[test_case("-1.shift_right 100", "-1"; "shift right negative")]
    #[test_case("5.shift_right 64", "0"; "shift right")]
    #[test_case("-5.step_to(number.infinity).next().get()", "-5"; "step_to")]
    #[test_case("size 0..=9223372036854775807", "9223372036854775807"; "range size")]
    #[test_case("size (-9223372036854775807..9223372036854775807)", "9223372036854775807"; "largest range")]
    #[test_case("(0..5).expanded(9223372036854775807).end()", "9223372036854775807"; "expanded")]
    #[test_case("m = {a: 1, b: 2, c: 3}\nm[0] = ('b', 5)\nsize m", "2"; "map index with existing key")]
    #[test_case("m = {}\nm.update number.nan, 1, |n| n + 1", "2"; "map update with nan")]
    #[test_case("o =\n  @call: |a, b, c| a + b + c\no([1, 2, 3]...)", "6"; "overridden call with packed arguments")]
    #[test_case("[1, 2, 3, 4, 5].step(2).to_list()", "[1, 3, 5]"; "step")]
    #[test_case("[1, 2, 3].step(9223372036854775807).to_list()", "[1]"; "step past the end")]
    #[test_case("[1, 2, 3].skip(5).to_list()", "[]"; "skip past the end")]
    #[test_case("[1, 2, 3, 4].skip(2).reversed().to_list()", "[4, 3]"; "skip reversed")]
    fn edge_cases(script: &str, expected: &str) {
        check(script, expected);
    }

    #[test]
    fn a_step_of_zero_is_an_error() {
        for script in ["1.step_to 5, 0", "1.5.step_to 5, 0", "1.step_to 5, 0.0"] {
            assert!(run(script).is_err());
        }
    }

    #[test_case("iterator.repeat(1).skip(1000000000000).next()"; "skip")]
    #[test_case("(0..9223372036854775807).skip(9000000000000000000).next_back()"; "skip from the back")]
    #[test_case("iterator.repeat(1).step(1000000000000).skip(1).next()"; "step")]
    fn heeds_the_execution_limit(script: &str) {
        match run(script) {
            Err(error) => assert!(matches!(error.error, ErrorKind::Timeout(_)), "{error}"),
            Ok(_) => panic!("Script didn't time out as expected"),
        }
    }

    // A failed call must not leave the wrong number of registers behind
    #[test]
    fn after_a_failed_call() {
        check(
            "
f = ||
  a, b, c, d = 1, 2, 3, 4
  try
    2(1...)
  catch _
    null
  x = not a
  e, f, g = 5, 6, 7
  (a, b, c, d, e, f, g, x)
f()"
            .trim(),
            "(1, 2, 3, 4, 5, 6, 7, false)",
        );
    }

    #[test_case("v = 5\no =\n  n: 7\n  a: || o.n\n  b: || v\no.a(), o.b()", "(7, 5)"; "two functions")]
    #[test_case("v = 5\no =\n  b: || v\n  n: 7\n  a: |x = 1| o.n + x\n  c: || v, o.n\no.a(), o.b(), o.c()", "(8, 5, (5, 7))"; "three functions")]
    #[test_case("o =\n  p:\n    q: || o.n\n    r: || o.p.q()\n  n: 4\no.p.r()", "4"; "nested")]
    #[test_case("fs = []\nfor i in 0..3\n  o =\n    n: i\n    a: || o.n\n    b: || i\n  fs.push o\nfs.each(|f| (f.a(), f.b())).to_list()", "[(0, 0), (1, 1), (2, 2)]"; "in a loop")]
    #[test_case("for i in 0..3\n  try\n    o =\n      n: i\n      a: || o.n\n      b: || i\n      c: if i < 2 then throw 'no'\n  catch _\n    0\no.a()", "2"; "after abandoned assignments")]
    #[test_case("o = [(|| size o), 1, (|| 3)]\no[0](), o[2]()", "(3, 3)"; "list")]
    #[test_case("f = |n| if n == 0 then 0 else 1 + f n - 1\nf 5", "5"; "recursive function")]
    fn functions_that_refer_to_what_contains_them(script: &str, expected: &str) {
        check(script, expected);
    }

    // The body of the function used to be executed
    #[test_case("|a| a\n1"; "function")]
    #[test_case("l = [1]\n(|a| l)\n1"; "capture")]
    #[test_case("(|a = 5| a)..0\n1"; "in an expression that fails later")]
    #[test_case("[(|| throw 'no')]\n1"; "in a list")]
    #[test_case("|| yield 5\n1"; "generator")]
    fn unused_functions(script: &str) {
        let script = script.replace(
            "(|a = 5| a)..0\n",
            "try\n  (|a = 5| a)..0\ncatch _\n  null\n",
        );
        check(&script, "1");
    }
}
