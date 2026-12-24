mod nested_values {
    use koto_bytecode::{CompilerSettings, ModuleLoader};
    use koto_runtime::prelude::*;
    use std::thread;
    use test_case::test_case;

    // A script can nest values as deeply as it likes, so freeing them must not take any stack for each
    // level. If it does, then the test process gets aborted.
    #[test_case("x = [x]"; "lists")]
    #[test_case("x = [0, x, 0]"; "lists with other values")]
    #[test_case("x = (x, 0)"; "tuples")]
    #[test_case("x = (x, 0, 0)[0..2]"; "tuple slices")]
    #[test_case("
  y = {}
  y.insert 'x', x
  x = y"; "maps")]
    #[test_case("x = make_captures x"; "function captures")]
    #[test_case("x = (0, 1).iter().chain([x])"; "iterator inputs")]
    #[test_case("x = (iterator.once x).skip 1"; "iterators in iterators")]
    #[test_case("x = make_generator x"; "generators")]
    #[test_case("x = [x].iter().peekable()"; "peekable iterators")]
    #[test_case("x = (iterator.once x).each |n| n"; "iterators with functions")]
    #[test_case("x = with_meta x"; "metamaps")]
    fn freed_without_overflowing_the_stack(nest: &str) {
        let script = format!(
            "
make_captures = |x| || x
make_generator = |x|
  yield 1
  yield x
with_meta = |x|
  @type: 'Nested'
  @meta x: x
x = 1
for i in 0..20000
  {nest}
x = null
42
"
        );
        thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || {
                let chunk = ModuleLoader::default()
                    .compile_script(&script, None, CompilerSettings::default())
                    .unwrap_or_else(|error| panic!("Error while compiling script: {error}"));
                match KotoVm::default().run(chunk) {
                    Ok(KValue::Number(n)) => assert_eq!(n, 42),
                    Ok(other) => panic!("Unexpected result: {}", other.type_as_string()),
                    Err(error) => panic!("Unexpected error: {error}"),
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
