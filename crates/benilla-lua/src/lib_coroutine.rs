//! The `coroutine` library as 5.1's `lbaselib.c` has it, on 5.0's coroutine machinery: 1.12's
//! engine links `lua_resume`, `lua_yield` and `lua_newthread` but registers no table, so a host
//! that wants the library installs these six ([`coroutine_library`]). 5.0's resume reports a
//! yield and an error alike, so a coroutine that failed is told apart by its stack, as the
//! engine's own resume asks it; it is dead after.

use crate::heap::{FuncObj, NativeFn};
use crate::value::{Value, V};
use crate::vm::{LuaError, Vm};

type R<T> = Result<T, LuaError>;

/// The library's functions, by name: `create`, `resume`, `running`, `status`, `wrap`, `yield`.
pub fn coroutine_library() -> [(&'static str, NativeFn); 6] {
    [
        ("create", create),
        ("resume", resume),
        ("running", running),
        ("status", status),
        ("wrap", wrap),
        ("yield", yield_),
    ]
}

/// `luaB_cocreate`: a Lua function, never a native, is the body.
fn create(vm: &mut Vm, nargs: usize) -> R<usize> {
    let f = vm.arg(nargs, 0);
    let lua = matches!(f.unpack(), V::Func(r) if matches!(vm.heap.func(r), FuncObj::Lua(_)));
    if !lua {
        return Err(vm.arg_error(1, "Lua function expected"));
    }
    let co = vm.new_thread(f);
    Ok(vm.ret1(Value::Thread(co)))
}

fn thread_arg(vm: &mut Vm, nargs: usize) -> R<crate::value::ThreadRef> {
    match vm.arg(nargs, 0).unpack() {
        V::Thread(t) => Ok(t),
        _ => Err(vm.arg_error(1, "coroutine expected")),
    }
}

/// `luaB_coresume`: `true` and what the body yielded or returned, or `false` and the error.
fn resume(vm: &mut Vm, nargs: usize) -> R<usize> {
    let co = thread_arg(vm, nargs)?;
    match vm.resume(co, nargs.saturating_sub(1))? {
        Ok(n) => {
            let at = vm.top - n;
            vm.ensure(vm.top + 2);
            vm.stack.copy_within(at..vm.top, at + 1);
            vm.stack[at] = Value::True;
            vm.top += 1;
            Ok(n + 1)
        }
        Err(e) => {
            vm.push(Value::False);
            vm.push(e);
            Ok(2)
        }
    }
}

/// `luaB_corunning`: the coroutine running, nil on the main state.
fn running(vm: &mut Vm, _nargs: usize) -> R<usize> {
    let v = vm.running_thread().map_or(Value::Nil, Value::Thread);
    Ok(vm.ret1(v))
}

/// `luaB_costatus`: "running", "suspended", "normal" or "dead".
fn status(vm: &mut Vm, nargs: usize) -> R<usize> {
    let co = thread_arg(vm, nargs)?;
    let name = vm.co_status(co).name();
    Ok(vm.ret_str(name.as_bytes()))
}

/// `luaB_cowrap`: a function that resumes a new coroutine and raises its error.
fn wrap(vm: &mut Vm, nargs: usize) -> R<usize> {
    create(vm, nargs)?;
    let co = vm.stack[vm.top - 1];
    let f = vm.new_closure("wrap", wrapped, vec![co]);
    Ok(vm.ret1(f))
}

/// `auxwrap`: a string error (a number is one) is raised again with the caller's position,
/// as `luaL_error` writes it; any other error value is raised as it is.
fn wrapped(vm: &mut Vm, nargs: usize) -> R<usize> {
    let V::Thread(co) = vm.upvalue(0).unpack() else {
        return Err(vm.rt_error("coroutine expected"));
    };
    match vm.resume(co, nargs)? {
        Ok(n) => Ok(n),
        Err(e) => match vm.tostr(e) {
            Some(s) => {
                let msg = vm.heap.str(s).to_vec();
                Err(vm.error_at_bytes(1, &msg))
            }
            None => Err(vm.throw(e)),
        },
    }
}

/// `luaB_yield`: every argument goes to the resume.
fn yield_(vm: &mut Vm, nargs: usize) -> R<usize> {
    vm.yield_values(nargs)
}
