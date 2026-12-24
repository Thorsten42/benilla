//! The `coroutine` library on the VM's own coroutines: each one a stack and frames of its own,
//! swapped in while it runs. What each case answers is stock Lua 5.1's, on 5.0's rules for what
//! may yield.

use benilla_lua::{Value, Vm};

fn state() -> Vm {
    let mut vm = benilla_lua::new_state();
    let t = vm.heap.new_table(0, 0);
    for (name, f) in benilla_lua::coroutine_library() {
        let k = vm.str(name.as_bytes());
        let f = vm.new_native(name, f);
        vm.heap.table_mut(t).set(k, f).unwrap();
    }
    vm.set_global("coroutine", Value::Table(t));
    vm
}

/// Run `src`; its results joined by spaces, or `err <message>`.
fn run(vm: &mut Vm, src: &str) -> String {
    match vm.exec(src.as_bytes(), b"=t") {
        Ok(vals) => vals
            .into_iter()
            .map(|v| vm.display(v))
            .collect::<Vec<_>>()
            .join(" "),
        Err(e) => format!("err {}", vm.display(e)),
    }
}

#[test]
fn a_generator_yields_and_takes_the_resumes_arguments() {
    let mut vm = state();
    let out = run(
        &mut vm,
        r#"local log = {}
        local co = coroutine.create(function(a, b)
          table.insert(log, "start " .. a .. " " .. b .. " " .. coroutine.status(coroutine.running()))
          local c = coroutine.yield(a + b)
          table.insert(log, "got " .. c)
          local d, e = coroutine.yield(c * 2, "two")
          table.insert(log, "got " .. d .. " " .. tostring(e))
          return "done", 9
        end)
        table.insert(log, coroutine.status(co))
        local ok, v = coroutine.resume(co, 1, 2)
        table.insert(log, tostring(ok) .. " " .. v .. " " .. coroutine.status(co))
        local ok2, x, y = coroutine.resume(co, 10)
        table.insert(log, tostring(ok2) .. " " .. x .. " " .. y)
        local ok3, r1, r2 = coroutine.resume(co, "d")
        table.insert(log, tostring(ok3) .. " " .. r1 .. " " .. r2 .. " " .. coroutine.status(co))
        local ok4, m = coroutine.resume(co)
        table.insert(log, tostring(ok4) .. " " .. m)
        return table.concat(log, "|"), coroutine.running(), type(co)"#,
    );
    assert_eq!(
        out,
        "suspended|start 1 2 running|true 3 suspended|got 10|true 20 two|got d nil|true done 9 dead|false cannot resume dead coroutine nil thread"
    );
}

#[test]
fn an_error_in_the_body_comes_back_from_resume_and_kills_it() {
    let mut vm = state();
    let out = run(
        &mut vm,
        r#"local handled = 0
        local co = coroutine.create(function()
          coroutine.yield(1)
          local t = nil
          return t.x
        end)
        local r = {}
        -- The resumer's own handler never runs for the body's error.
        xpcall(function()
          table.insert(r, tostring(coroutine.resume(co)))
          local ok, e = coroutine.resume(co)
          table.insert(r, tostring(ok) .. " " .. e)
        end, function(e) handled = handled + 1 return e end)
        table.insert(r, coroutine.status(co))
        local ok, e = coroutine.resume(co)
        table.insert(r, tostring(ok) .. " " .. e)
        table.insert(r, handled)
        local co2 = coroutine.create(function() error({}) end)
        local ok2, e2 = coroutine.resume(co2)
        table.insert(r, tostring(ok2) .. " " .. type(e2))
        return table.concat(r, "|")"#,
    );
    assert_eq!(
        out,
        "true|false t:5: attempt to index local `t' (a nil value)|dead|false cannot resume dead coroutine|0|false table"
    );
}

#[test]
fn only_the_body_itself_may_yield() {
    let mut vm = state();
    let out = run(
        &mut vm,
        r#"local r = {}
        local ok, e = pcall(coroutine.yield, 1)
        table.insert(r, tostring(ok) .. " " .. e)
        -- Across a protected call: refused, and the body goes on.
        local co = coroutine.create(function()
          local ok, e = pcall(coroutine.yield, 2)
          coroutine.yield(tostring(ok) .. " " .. e)
          -- Across a metamethod: refused too.
          local t = setmetatable({}, {__index = function() return coroutine.yield(3) end})
          return t.x
        end)
        local _, a = coroutine.resume(co)
        table.insert(r, a)
        local ok2, b = coroutine.resume(co)
        table.insert(r, tostring(ok2) .. " " .. b)
        return table.concat(r, "|")"#,
    );
    assert_eq!(
        out,
        "false attempt to yield across metamethod/C-call boundary|false attempt to yield across metamethod/C-call boundary|false attempt to yield across metamethod/C-call boundary"
    );
}

#[test]
fn a_wrapped_coroutine_raises_its_error_at_the_caller() {
    let mut vm = state();
    let out = run(
        &mut vm,
        r#"local gen = coroutine.wrap(function(n)
          for i = 1, n do coroutine.yield(i) end
          return "end"
        end)
        local r = { gen(3), gen(), gen(), gen() }
        local ok, e = pcall(function() local v = gen() return v end)
        table.insert(r, e)
        local bad = coroutine.wrap(function() error("boom") end)
        local ok2, e2 = pcall(function() local v = bad() return v end)
        table.insert(r, e2)
        local raw = coroutine.wrap(function() error({1}, 0) end)
        local ok3, e3 = pcall(raw)
        table.insert(r, type(e3))
        local ok4, e4 = pcall(function() local v = coroutine.create(print) return v end)
        table.insert(r, e4)
        local ok5, e5 = pcall(function() local v = coroutine.resume({}) return v end)
        table.insert(r, e5)
        return table.concat(r, "|")"#,
    );
    assert_eq!(
        out,
        "1|2|3|end|t:6: cannot resume dead coroutine|t:9: t:8: boom|table|t:14: bad argument #1 to `create' (Lua function expected)|t:16: bad argument #1 to `resume' (coroutine expected)"
    );
}

#[test]
fn upvalues_are_shared_across_the_switch() {
    let mut vm = state();
    let out = run(
        &mut vm,
        r#"local shared = 1
        local get, set
        local co = coroutine.create(function()
          local inner = "a"
          get = function() return inner .. shared end
          set = function(v) inner = v end
          coroutine.yield()
          shared = shared + 1
          coroutine.yield(inner)
          inner = inner .. "!"
          return inner
        end)
        coroutine.resume(co)
        local r = { get() }
        set("b")
        shared = 10
        local _, v = coroutine.resume(co)
        table.insert(r, v .. shared)
        table.insert(r, get())
        local _, w = coroutine.resume(co)
        table.insert(r, w .. " " .. get())
        set("c")
        table.insert(r, get())
        return table.concat(r, "|")"#,
    );
    assert_eq!(out, "a1|b11|b11|b! b!11|c11");
}

#[test]
fn a_coroutine_that_resumes_another_is_normal() {
    let mut vm = state();
    let out = run(
        &mut vm,
        r#"local outer
        local inner = coroutine.create(function()
          coroutine.yield(coroutine.status(outer) .. " " .. coroutine.status(coroutine.running()))
          return "inner done"
        end)
        outer = coroutine.create(function()
          local _, s = coroutine.resume(inner)
          local ok, e = coroutine.resume(outer)
          coroutine.yield(s .. " " .. e)
          local _, d = coroutine.resume(inner)
          return d
        end)
        local _, a = coroutine.resume(outer)
        local _, b = coroutine.resume(outer)
        return a .. "|" .. b .. "|" .. coroutine.status(inner)"#,
    );
    assert_eq!(
        out,
        "normal running cannot resume running coroutine|inner done|dead"
    );
}

#[test]
fn a_tail_called_yield_and_a_deep_body_keep_their_places() {
    let mut vm = state();
    let out = run(
        &mut vm,
        r#"local function deep(n)
          if n == 0 then return coroutine.yield("bottom") end
          local v = deep(n - 1)
          return v + 1
        end
        local co = coroutine.create(function() return deep(500) end)
        local _, b = coroutine.resume(co)
        local _, v = coroutine.resume(co, 0)
        local each = coroutine.wrap(function(t)
          for k, v in pairs(t) do coroutine.yield(k, v) end
        end)
        local k, x = each({ seven = 7 })
        return b, v, k, x"#,
    );
    assert_eq!(out, "bottom 500 seven 7");
}

#[test]
fn suspended_coroutines_survive_a_collection_at_every_safe_point() {
    let mut vm = state();
    vm.gc_stress = true;
    let out = run(
        &mut vm,
        r#"local cos = {}
        for i = 1, 20 do
          cos[i] = coroutine.create(function(a)
            local t = { a, tostring(a) .. "x" }
            local f = function() return t[2] end
            for j = 1, 3 do
              local s = coroutine.yield(f() .. j)
              t[2] = s
            end
            return t[1] .. f()
          end)
        end
        local out = {}
        for round = 1, 4 do
          for i = 1, 20 do
            local ok, v = coroutine.resume(cos[i], round == 1 and i or ("r" .. round))
            if i == 20 then table.insert(out, tostring(ok) .. " " .. v) end
          end
          collectgarbage()
        end
        return table.concat(out, "|")"#,
    );
    assert_eq!(out, "true 20x1|true r22|true r33|true 20r4");
}

#[test]
fn a_dead_coroutine_is_collected() {
    let mut vm = state();
    run(&mut vm, "collectgarbage()");
    let before = vm.heap.bytes();
    run(
        &mut vm,
        r#"for i = 1, 200 do
          local co = coroutine.create(function() coroutine.yield() end)
          coroutine.resume(co)
        end
        collectgarbage()"#,
    );
    let after = vm.heap.bytes();
    assert!(after < before + 4096, "{before} -> {after}");
}

#[test]
fn a_panic_inside_a_coroutine_leaves_the_vm_usable() {
    let mut vm = state();
    vm.register("boom", |_, _| panic!("a native broke"));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run(
            &mut vm,
            "Co = coroutine.create(function() coroutine.yield(1) boom() end) \
             coroutine.resume(Co) coroutine.resume(Co)",
        )
    }));
    assert!(r.is_err());
    let out = run(
        &mut vm,
        r#"local co = coroutine.create(function(a) return coroutine.yield(a) + 1 end)
        local _, a = coroutine.resume(co, 4)
        local _, b = coroutine.resume(co, 5)
        return coroutine.status(Co), a, b, coroutine.running()"#,
    );
    assert_eq!(out, "dead 4 6 nil");
}

/// ClassicAPI's profile: a yield's call ends at the yield, and a body's time suspended is no
/// one's.
#[test]
fn the_function_profile_follows_each_coroutine() {
    const SLEEP_MS: u64 = 3;
    let mut vm = state();
    vm.register("Sleep", |_, _| {
        std::thread::sleep(std::time::Duration::from_millis(SLEEP_MS));
        Ok(0)
    });
    vm.exec(
        b"function Body() for i = 1, 3 do Sleep() coroutine.yield() end end \
          function Driver() local co = coroutine.create(Body) \
            for i = 1, 4 do coroutine.resume(co) Sleep() Sleep() end end",
        b"=t",
    )
    .unwrap();
    vm.set_function_profile(true);
    vm.exec(b"Driver()", b"=driver").unwrap();
    let rec = |vm: &mut Vm, g: &str| {
        let f = vm.get_global(g).as_func().unwrap();
        vm.function_profile().unwrap().record(f)
    };
    let (body, driver, sleep) = (
        rec(&mut vm, "Body"),
        rec(&mut vm, "Driver"),
        rec(&mut vm, "Sleep"),
    );
    let ms = 1_000_000;
    assert_eq!((body.calls, driver.calls, sleep.calls), (1, 1, 11));
    // The body's own time is its code alone: neither its sleeps nor the driver's while it waits.
    assert!(body.time < SLEEP_MS * ms, "{body:?}");
    assert!(driver.total >= 11 * SLEEP_MS * ms, "{driver:?}");
}
