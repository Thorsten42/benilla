//! pfUI carry: the Lua 5.1 expressions a pfUI state takes (`Heap::set_pfui_lua51`), and a
//! stock state's grammar left as the 1.12 client's.

fn run_on(lua51: bool, src: &str) -> Result<Vec<String>, String> {
    let mut vm = benilla_lua::new_state();
    vm.heap.set_pfui_lua51(lua51);
    match vm.exec(src.as_bytes(), b"=t") {
        Ok(vs) => Ok(vs.into_iter().map(|v| vm.display(v)).collect()),
        Err(e) => Err(vm.display(e)),
    }
}

fn ok(src: &str) -> Vec<String> {
    run_on(true, src).unwrap_or_else(|e| panic!("{src}: {e}"))
}

#[test]
fn modulo_takes_the_divisors_sign_as_5_1_does() {
    assert_eq!(
        ok("return 7 % 3, -7 % 3, 7 % -3, 5.5 % 2"),
        ["1", "2", "-2", "1.5"]
    );
    assert_eq!(
        ok("local a, b = 10, 4 return a % b * 2, 1 + 9 % 4"),
        ["4", "2"]
    );
    assert_eq!(ok("return '9' % 4"), ["1"]);
    assert!(run_on(true, "return {} % 2")
        .unwrap_err()
        .contains("perform arithmetic on"));
}

#[test]
fn length_reads_a_strings_bytes_and_a_tables_border() {
    assert_eq!(
        ok("local t = {1, 2, 3} return #t, #'abcd', #{}"),
        ["3", "4", "0"]
    );
    assert_eq!(ok("local s = 'xy' return #s + 1, -#s"), ["3", "-2"]);
    assert!(run_on(true, "return #5")
        .unwrap_err()
        .contains("get length of"));
}

#[test]
fn dots_are_the_varargs_in_a_function_and_the_chunks_arguments() {
    assert_eq!(
        ok("local function f(...) return ... end return f(1, nil, 3)"),
        ["1", "nil", "3"]
    );
    assert_eq!(
        ok("local function f(a, ...) local t = {...} return a, table.getn(t) end return f(9, 1, 2)"),
        ["9", "2"]
    );
    assert_eq!(ok("local x, y = ... return x, y"), ["nil", "nil"]);
    // A vararg function forwarding its own `...` through an indexed callee in a closure, as
    // pfUI's ID companions do.
    assert_eq!(
        ok("local src = { add = function(a, b) return a + b end }
            local fns = {}
            for name, source in pairs({ plus = 'add' }) do
              fns[name] = function(...) return src[source](...) end
            end
            return fns.plus(2, 5)"),
        ["7"]
    );
    assert!(run_on(true, "local function f() return ... end")
        .unwrap_err()
        .contains("outside a vararg function"));
}

#[test]
fn a_stock_state_keeps_the_1_12_grammar() {
    for src in [
        "return 7 % 3",
        "return #'abc'",
        "local function f(...) return ... end",
    ] {
        assert!(
            run_on(false, src).is_err(),
            "{src} compiled on a stock state"
        );
    }
    // `arg` at chunk level stays the global it is in 5.0, on either state.
    assert_eq!(run_on(false, "arg = 4 return arg").unwrap(), ["4"]);
    assert_eq!(ok("arg = 4 return arg"), ["4"]);
}

#[test]
fn each_pass_of_a_loop_has_its_own_variables() {
    // 5.1: a closure made in the body keeps its pass's values, in a generic and a numeric for.
    assert_eq!(
        ok("local fns = {}
            for name, v in pairs({ a = 1 }) do fns[name] = function() return v end end
            for i = 1, 3 do fns[i] = function() return i end end
            return fns.a(), fns[1](), fns[3]()"),
        ["1", "1", "3"]
    );
    // A break out of a pass that captured its variables closes them too.
    assert_eq!(
        ok(
            "local f for i = 1, 5 do f = function() return i end if i == 2 then break end end
            return f()"
        ),
        ["2"]
    );
    // 5.0 shares one set across the loop; a stock state keeps that.
    assert_eq!(
        run_on(
            false,
            "local f for i = 1, 3 do if i == 1 then f = function() return i end end end return f()"
        )
        .unwrap()
        .len(),
        1
    );
}

/// A pfUI state takes 5.1's 60 upvalues per function, as ClassicAPI's `luasyntax/Upvalues.cpp`
/// raises the client's 32; a stock state keeps 32.
#[test]
fn a_function_takes_sixty_upvalues_where_the_stock_grammar_takes_32() {
    let names = |n: usize| {
        (1..=n)
            .map(|i| format!("v{i}"))
            .collect::<Vec<_>>()
            .join(",")
    };
    let ups = |n: usize| {
        format!(
            "local {} = {}\nlocal f = function() return {} end return table.getn({{f()}})",
            names(n),
            (1..=n).map(|i| i.to_string()).collect::<Vec<_>>().join(","),
            names(n)
        )
    };
    assert_eq!(ok(&ups(60)), ["60"]);
    assert!(run_on(true, &ups(61))
        .unwrap_err()
        .contains("too many upvalues (limit=60)"));
    assert!(run_on(false, &ups(33))
        .unwrap_err()
        .contains("too many upvalues (limit=32)"));
}

/// A library that finds 5.1's `...` stops calling `table.setn`, so the size a table remembers
/// from before it was emptied must not count (ClassicAPI's `table/Length.cpp`): Dewdrop and
/// Tablet reuse their menu tables this way.
#[test]
fn an_emptied_table_is_empty_to_the_table_library() {
    let reused = "local t = {}
        table.insert(t, 'a') table.insert(t, 'b') table.insert(t, 'c')
        for k in pairs(t) do t[k] = nil end
        local size = table.getn(t)
        table.insert(t, 'x')
        return size, t[1], t[4], table.getn(t)";
    assert_eq!(ok(reused), ["0", "x", "nil", "1"]);
    assert_eq!(
        run_on(false, reused).unwrap(),
        ["3", "nil", "x", "4"],
        "1.12's own library keeps the size"
    );
    // Every reader of the size: remove, concat, sort, foreachi and unpack.
    assert_eq!(
        ok("local function emptied()
              local t = {} for i = 1, 5 do table.insert(t, i) end
              for i = 3, 5 do t[i] = nil end
              return t
            end
            local seen = 0
            table.foreachi(emptied(), function() seen = seen + 1 end)
            local sorted = emptied()
            table.sort(sorted, function(a, b) return a > b end)
            return table.concat(emptied(), ','), seen, sorted[1], table.remove(emptied()),
              table.getn({ unpack(emptied()) })"),
        ["1,2", "2", "2", "2", "2"]
    );
    // One element, taken out and put back: the size is stale by one alone.
    assert_eq!(
        ok(
            "local t = {} table.insert(t, 'a') t[1] = nil table.insert(t, 'b')
            return t[1], t[2]"
        ),
        ["b", "nil"]
    );
    // A size read writes nothing back: the slots filled again count again.
    assert_eq!(
        ok("local t = {} for i = 1, 3 do table.insert(t, i) end
            t[3] = nil local short = table.getn(t) t[3] = 'again'
            return short, table.getn(t)"),
        ["2", "3"]
    );
}

/// Where the nil at the end belongs to the size: a vararg's count, a slot `table.insert(t, nil)`
/// kept on purpose, and a slot the collector emptied.
#[test]
fn a_nil_at_the_end_counts_where_it_was_put_or_collected() {
    assert_eq!(
        ok("local function count(...) return table.getn(arg) end
            return count(1, nil, nil), table.getn({ n = 3 }), table.getn({ 'a', n = 4 })"),
        ["3", "3", "4"]
    );
    // Waterfall's option lists: a nil for the option without a value, the next one after it.
    assert_eq!(
        ok(
            "local t = {} table.insert(t, 'key') table.insert(t, nil) table.insert(t, 'next')
            return t[2], t[3], table.getn(t)"
        ),
        ["nil", "next", "3"]
    );
    // The mark holds for the size it was made at, no later one.
    assert_eq!(
        ok(
            "local t = {} table.insert(t, 'a') table.insert(t, nil) table.insert(t, 'c')
            t[3] = nil
            return table.getn(t)"
        ),
        ["1"]
    );
    // Compost's second cache: weak values, whose holes are the collector's.
    assert_eq!(
        ok("local function size(mode)
              local t = setmetatable({}, { __mode = mode })
              for i = 1, 3 do table.insert(t, i) end
              t[3] = nil
              return table.getn(t)
            end
            return size('v'), size('kv'), size('k'), size(nil)"),
        ["3", "3", "2", "2"]
    );
}

/// `xpcall(f, handler, ...)` hands `f` the rest (ClassicAPI's `baselib/XPCall.cpp`); 1.12's calls
/// it with nothing.
#[test]
fn xpcall_hands_the_function_its_arguments() {
    assert_eq!(
        ok("local function sum(a, b) return a + b, b end
            return xpcall(sum, function(e) return e end, 2, 5)"),
        ["true", "7", "5"]
    );
    assert_eq!(
        ok("return xpcall(function(...) return arg.n, arg[2] end, function() end, nil, 'b', nil)"),
        ["true", "3", "b"]
    );
    assert_eq!(
        ok("return xpcall(function(text) error(text, 0) end,
                          function(e) return 'handled ' .. e end, 'it')"),
        ["false", "handled it"]
    );
    assert_eq!(
        ok("return xpcall(function() end, function() end)"),
        ["true"]
    );
    assert_eq!(
        run_on(
            false,
            "return xpcall(function(a) return a end, function() end, 5)"
        )
        .unwrap(),
        ["true", "nil"]
    );
}

/// 5.1's options of `collectgarbage` (ClassicAPI's `baselib/CollectGarbage.cpp`), where 1.12's
/// takes a number alone.
#[test]
fn collectgarbage_takes_5_1s_options() {
    assert_eq!(
        ok("local used = gcinfo()
            local count = collectgarbage('count')
            return type(count), math.abs(count - used) < 2"),
        ["number", "true"]
    );
    assert_eq!(
        ok("local t = {} for i = 1, 20000 do t[i] = {} end
            t = nil
            local before = collectgarbage('count')
            local answer = collectgarbage('collect')
            return answer, collectgarbage('count') < before - 500"),
        ["0", "true"]
    );
    assert_eq!(
        ok(
            "return collectgarbage('step'), collectgarbage('step', 200), collectgarbage('stop'),
              collectgarbage('restart'), collectgarbage('setpause', 110),
              collectgarbage('setstepmul', 200)"
        ),
        ["true", "true", "0", "0", "0", "0"]
    );
    for option in ["generational", "100"] {
        let raised = run_on(true, &format!("collectgarbage('{option}')")).unwrap_err();
        assert!(
            raised.contains(&format!(
                "bad argument #1 to 'collectgarbage' (invalid option '{option}')"
            )),
            "{raised}"
        );
    }
    // A number, or nothing, is 1.12's threshold still.
    assert_eq!(
        ok("collectgarbage(300000) local _, threshold = gcinfo() return threshold"),
        ["300000"]
    );
    assert!(run_on(false, "collectgarbage('count')")
        .unwrap_err()
        .contains("number expected, got string"));
}
