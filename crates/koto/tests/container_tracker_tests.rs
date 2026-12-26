mod container_tracker {
    use koto::{
        derive::*,
        prelude::*,
        runtime::{ContainerTracker, Result},
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use test_case::test_case;

    thread_local! {
        static COUNTER: &'static AtomicUsize = Box::leak(Box::default());
    }

    // Counts how many of its instances exist in the current thread
    #[derive(KotoType, KotoCopy)]
    #[koto(runtime = koto::runtime)]
    struct Counted(&'static AtomicUsize);

    impl Counted {
        fn new() -> Self {
            let counter = COUNTER.with(|counter| *counter);
            counter.fetch_add(1, Ordering::Relaxed);
            Self(counter)
        }

        fn count() -> usize {
            COUNTER.with(|counter| counter.load(Ordering::Relaxed))
        }
    }

    impl Clone for Counted {
        fn clone(&self) -> Self {
            Self::new()
        }
    }

    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::Relaxed);
        }
    }

    #[koto_impl(runtime = koto::runtime)]
    impl Counted {}

    impl KotoObject for Counted {}

    fn koto_with(tracker: &ContainerTracker) -> Koto {
        let koto =
            Koto::with_settings(KotoSettings::default().with_container_tracker(tracker.clone()));
        koto.prelude()
            .add_fn("counted", |_| Ok(KObject::from(Counted::new()).into()));
        koto
    }

    fn run(koto: &mut Koto, script: &str) -> Result<KValue> {
        match koto.compile_and_run(script) {
            Ok(value) => Ok(value),
            Err(error) => panic!("{error}\n{script}"),
        }
    }

    #[test_case("x = [counted()]\nx.push x"; "list")]
    #[test_case("x = [counted()]\nx.push 1\nx[1] = x"; "list assignment")]
    #[test_case("x = [counted()]\nx.insert 0, x"; "list insert")]
    #[test_case("x = [counted()]\nx.extend [1, x]"; "list extend")]
    #[test_case("x = [1]\nx.fill [x, counted()]"; "list fill")]
    #[test_case("x = [counted()]\nx.resize 5, x"; "list resize")]
    #[test_case("x = [counted()]\nx.resize_with 5, || x"; "list resize_with")]
    #[test_case("x = [counted(), 1]\nx.transform |n| (n, x)"; "list transform")]
    #[test_case("x = [counted()]\ny = [x]\nx.push y"; "two lists")]
    #[test_case("x = [counted()]\nx.push (1, (2, x))"; "in a tuple")]
    #[test_case("x = [counted()]\nx.push x.iter()"; "in an iterator")]
    #[test_case("x = [counted()]\nx.push x.each |n| n, x"; "in an adaptor")]
    #[test_case("x = [counted()]\nx.push x.peekable()"; "in an object")]
    #[test_case("x = {c: counted()}\nx.x = x"; "map")]
    #[test_case("x = {c: counted()}\nx.insert 'x', x"; "map insert")]
    #[test_case("x = {c: counted()}\nx.extend {x}"; "map extend")]
    #[test_case("x = {c: counted()}\nx.update 'x', |_| x"; "map update")]
    #[test_case("x = {c: counted()}\nx[0] = ('x', [x, counted()])"; "map index assignment")]
    #[test_case("x = {c: counted()}\ny =\n  @base: x\nx.y = y"; "metamap")]
    #[test_case("c = counted()\nf = |n| if n == 0 then c else f n - 1\nf 5"; "recursive function")]
    #[test_case("c = counted()\nx =\n  a: || x.b()\n  b: || c\nx.a()"; "functions in a map")]
    #[test_case("c = counted()\nx =\n  @display: || x, c\n  @+: |o| x"; "overridden operators")]
    #[test_case("
m = {c: counted()}
g = ||
  yield 1
  yield m
m.g = g()
m.g.next()"; "generator")]
    #[test_case("x = [counted()]\nx.push x\ntry\n  throw x\ncatch e\n  null"; "thrown")]
    #[test_case("export x = [counted()]\nx.push x"; "exported")]
    #[test_case("list.extra = [counted()]\nlist.extra.push list"; "core library")]
    fn cycles_are_freed(script: &str) {
        // Results are wrapped, so that a script can end with anything
        let script = format!("{script}\nnull");

        // Without a tracker something is left, otherwise there's nothing to be tested
        let unused = ContainerTracker::default();
        let mut koto = Koto::new();
        koto.prelude()
            .add_fn("counted", |_| Ok(KObject::from(Counted::new()).into()));
        run(&mut koto, &script).unwrap();
        drop(koto);
        let left = Counted::count();
        assert!(left > 0, "nothing is left");
        assert_eq!(unused.container_count(), 0);

        let tracker = ContainerTracker::default();
        for _ in 0..3 {
            let mut koto = koto_with(&tracker);
            run(&mut koto, &script).unwrap();
            drop(koto);
            assert!(Counted::count() > left);
            tracker.empty_containers();
            assert_eq!(Counted::count(), left);
            assert_eq!(tracker.container_count(), 0);
        }
    }

    #[test]
    fn the_runtime_can_be_used_until_the_containers_are_emptied() {
        let tracker = ContainerTracker::default();
        let mut koto = koto_with(&tracker);
        run(&mut koto, "export x = [1, 2]\nx.push x\nexport y = [x, 3]").unwrap();
        run(&mut koto, "assert_eq x[2][2][1], 2\nassert_eq y[1], 3").unwrap();
        assert!(tracker.container_count() > 0);
        drop(koto);
        tracker.empty_containers();
        assert_eq!(tracker.container_count(), 0);

        // Nothing is shared with other runtimes
        let other = ContainerTracker::default();
        let mut koto = koto_with(&other);
        run(
            &mut koto,
            "x = [1]\nx.push x\nassert_eq [3, 1].sort(), [1, 3]",
        )
        .unwrap();
        assert_eq!(tracker.container_count(), 0);
    }

    // The only thing that's captured here is the function itself
    #[test]
    fn functions_that_only_refer_to_themselves() {
        let tracker = ContainerTracker::default();
        let mut koto = koto_with(&tracker);
        run(&mut koto, "f = |n| if n == 0 then 0 else f n - 1\nf 5").unwrap();
        drop(koto);
        assert_eq!(tracker.container_count(), 1);
        tracker.empty_containers();
        assert_eq!(tracker.container_count(), 0);
    }

    #[test]
    fn temporary_containers_do_not_add_up() {
        let tracker = ContainerTracker::default();
        let mut koto = koto_with(&tracker);
        run(
            &mut koto,
            "
for i in 0..20000
  x = [i]
  x.push [i]
  y = {i}
  y.x = x
  f = || y
null",
        )
        .unwrap();
        assert!(tracker.container_count() < 100);
    }

    #[test]
    fn a_long_chain_is_freed_without_overflowing_the_stack() {
        let tracker = ContainerTracker::default();
        let mut koto = koto_with(&tracker);
        run(
            &mut koto,
            "
first = [counted()]
x = first
for _ in 0..200000
  next = [1]
  next.push x
  x = next
first.push x
null",
        )
        .unwrap();
        drop(koto);
        assert_eq!(Counted::count(), 1);
        tracker.empty_containers();
        assert_eq!(Counted::count(), 0);
    }
}
