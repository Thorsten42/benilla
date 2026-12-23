//! The per-function profile (`benilla_lua::fprof`): 3.3.5's own and inclusive time per closure,
//! its call count, recursion counted once, tail calls, natives, errors that unwind frames, and
//! records dropped with their function.

use benilla_lua::fprof::FnRecord;
use benilla_lua::{Value, Vm};

const SLEEP_MS: u64 = 3;
const MS: u64 = 1_000_000;

fn vm() -> Vm {
    let mut vm = benilla_lua::new_state();
    vm.register("Sleep", |_, _| {
        std::thread::sleep(std::time::Duration::from_millis(SLEEP_MS));
        Ok(0)
    });
    vm
}

fn rec(vm: &mut Vm, global: &str) -> FnRecord {
    let f = vm.get_global(global).as_func().expect("a function");
    vm.function_profile().expect("profiling").record(f)
}

/// Own time is what the function ran itself; inclusive time adds its callees; a native's call
/// is all its own.
#[test]
fn own_and_inclusive_time_split_at_each_call() {
    let mut vm = vm();
    vm.exec(
        b"function Inner() Sleep() end \
          function Outer() Sleep() Inner() Inner() end",
        b"@Interface\\AddOns\\A\\A.lua",
    )
    .unwrap();
    vm.set_function_profile(true);
    vm.exec(b"Outer() Outer()", b"=driver").unwrap();
    let outer = rec(&mut vm, "Outer");
    let inner = rec(&mut vm, "Inner");
    let sleep = rec(&mut vm, "Sleep");
    assert_eq!((outer.calls, inner.calls, sleep.calls), (2, 4, 6));
    assert!(sleep.time >= 6 * SLEEP_MS * MS && sleep.time == sleep.total);
    assert!(inner.total >= 4 * SLEEP_MS * MS);
    // Its sleeps are the native's and its callee's: what is left is its own code.
    assert!(outer.time < SLEEP_MS * MS, "{outer:?}");
    assert!(outer.total >= 6 * SLEEP_MS * MS, "{outer:?}");
    assert!(outer.total >= inner.total + outer.time);
}

/// A function that recurses counts each call but its span once.
#[test]
fn recursion_is_counted_once_in_the_inclusive_time() {
    let mut vm = vm();
    vm.exec(
        b"function Rec(n) if n > 0 then Rec(n - 1) else Sleep() end end",
        b"=t",
    )
    .unwrap();
    vm.set_function_profile(true);
    vm.exec(b"Rec(4)", b"=driver").unwrap();
    let r = rec(&mut vm, "Rec");
    assert_eq!(r.calls, 5);
    // Five nested spans would count the sleep five times.
    assert!(
        r.total >= SLEEP_MS * MS && r.total < 3 * SLEEP_MS * MS,
        "{r:?}"
    );
}

/// A tail call is a call, and the function it replaced ends its time there.
#[test]
fn a_tail_call_counts_and_ends_the_caller() {
    let mut vm = vm();
    vm.exec(
        b"function Callee() Sleep() end function Tail() return Callee() end",
        b"=t",
    )
    .unwrap();
    vm.set_function_profile(true);
    vm.exec(b"Tail() Tail() Tail()", b"=driver").unwrap();
    let tail = rec(&mut vm, "Tail");
    let callee = rec(&mut vm, "Callee");
    assert_eq!((tail.calls, callee.calls), (3, 3));
    assert!(callee.total >= 3 * SLEEP_MS * MS);
    assert!(tail.total < SLEEP_MS * MS, "{tail:?}");
}

/// Frames an error unwinds leave without a return: their caller's span still ends at its own
/// return, so a later run is measured as before.
#[test]
fn an_error_unwinding_frames_leaves_the_counts_consistent() {
    let mut vm = vm();
    vm.exec(
        b"function Fail() error('x') end \
          function Guard() local ok = pcall(Fail) Sleep() return ok end",
        b"=t",
    )
    .unwrap();
    vm.set_function_profile(true);
    vm.exec(b"Guard() Guard()", b"=driver").unwrap();
    let guard = rec(&mut vm, "Guard");
    assert_eq!(guard.calls, 2);
    assert!(guard.total >= 2 * SLEEP_MS * MS, "{guard:?}");
    // An error out to the host, then a run that measures normally.
    assert!(vm.exec(b"Fail()", b"=driver").is_err());
    vm.exec(b"Guard()", b"=driver").unwrap();
    let guard = rec(&mut vm, "Guard");
    assert_eq!(guard.calls, 3);
    assert!(guard.total >= 3 * SLEEP_MS * MS, "{guard:?}");
    assert_eq!(rec(&mut vm, "Fail").calls, 4);
}

/// The same script answers the same with the profile on as off.
#[test]
fn a_profile_changes_no_result() {
    let script: &[u8] =
        b"local function fib(n) if n < 2 then return n end return fib(n-1) + fib(n-2) end \
        local t = {} for i = 1, 200 do t[i] = string.format('%d', fib(math.mod(i, 15))) end \
        local ok, e = pcall(function() local x = nil; return x.y end) \
        local function tail(n) if n == 0 then return 'done' end return tail(n - 1) end \
        return table.concat(t, ','), ok, e, tail(500), select and 1 or 0";
    let run = |on: bool| {
        let mut vm = vm();
        vm.set_function_profile(on);
        let out = vm.exec(script, b"=same").unwrap();
        out.into_iter()
            .map(|v| vm.display(v))
            .collect::<Vec<String>>()
    };
    assert_eq!(run(false), run(true));
}

/// A collected function's record goes with it, and resetting clears the counts.
#[test]
fn records_go_with_their_function_and_reset_clears_them() {
    let mut vm = vm();
    vm.set_function_profile(true);
    vm.exec(b"Temp = function() end Temp() Temp()", b"=t")
        .unwrap();
    let f = vm.get_global("Temp").as_func().unwrap();
    assert_eq!(vm.function_profile().unwrap().record(f).calls, 2);
    vm.function_profile_mut().unwrap().reset();
    assert_eq!(vm.function_profile().unwrap().record(f).calls, 0);
    vm.exec(b"Temp()", b"=t").unwrap();
    vm.set_global("Temp", Value::Nil);
    vm.full_gc();
    assert!(!vm.heap.func_live(f));
    assert_eq!(
        vm.function_profile().unwrap().record(f),
        FnRecord::default()
    );
    vm.set_function_profile(false);
    assert!(vm.function_profile().is_none());
}
