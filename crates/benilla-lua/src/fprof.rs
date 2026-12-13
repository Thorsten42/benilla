//! Per-function script profiling: 3.3.5's `Profile {calls, depth, start, time, totaltime}` per
//! closure, kept from the interpreter's own call and return points. 1.12 keeps none; the client
//! ClassicAPI extends keeps it from Lua 5.0's call and return hooks, and so does this VM: while a
//! profile is on ([`crate::Vm::set_function_profile`]) the interpreter runs its slow dispatch loop,
//! which reports every call (a tail call included) and every return here. Off, the interpreter
//! has no profile and its fast loop runs as before; the only checks left are on paths that already
//! branch on [`crate::Vm`]'s hook flag, or that run once per host call.
//!
//! The arithmetic is 3.3.5's, as `luaV_execute_profile` and `luaD_precall_profile` keep it:
//!
//! - a Lua function's `time` is its own running time: each call it makes ends a segment and its
//!   return ends the last one;
//! - its `depth` counts the calls it has outstanding: going 0 to 1 starts a span (`start`), and
//!   the return that brings it back to 0 adds the span to `total`, which also takes the segments
//!   run at depth 0, so `total` is the inclusive time with recursion counted once;
//! - a native's `time` and `total` both take its whole call;
//! - `calls` counts every call, a tail call included.
//!
//! A shadow of the frame list knows each event's caller. Frames an error unwinds leave no return:
//! the next event (or the host's return out of the VM) drops them, and each dropped frame that had
//! a call outstanding loses that depth without any time, as 3.3.5's `luaD_pcall` error path does.
//!
//! Records are kept by function slot and cleared when a collection frees the function, as
//! ClassicAPI drops a collected closure's record.
//!
//! Follows ClassicAPI's `profile/Cpu.cpp`.

use std::time::Instant;

use crate::value::FuncRef;

/// One function's profile ([`FuncProfile::record`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FnRecord {
    /// Calls, tail calls included.
    pub calls: u32,
    depth: i32,
    start: u64,
    /// Own running time, in nanoseconds.
    pub time: u64,
    /// Inclusive time, in nanoseconds: the function and everything it called.
    pub total: u64,
}

/// A running frame as the profile sees it. Each coroutine keeps the shadow of its own frames.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shadow {
    func: u32,
    /// The frame's index in the VM's frame list.
    level: u32,
    native: bool,
    /// When this frame's running segment began.
    last: u64,
    /// When the call began (a native's whole call).
    call_start: u64,
    /// A yield's call, charged when its coroutine yielded: its return charges nothing.
    done: bool,
}

/// The per-function profile of one VM ([`crate::Vm::set_function_profile`]).
#[derive(Clone, Debug)]
pub struct FuncProfile {
    epoch: Instant,
    records: Vec<FnRecord>,
    stack: Vec<Shadow>,
}

impl Default for FuncProfile {
    fn default() -> Self {
        FuncProfile {
            epoch: Instant::now(),
            records: Vec::new(),
            stack: Vec::new(),
        }
    }
}

impl FuncProfile {
    #[inline]
    fn now(&self) -> u64 {
        self.epoch.elapsed().as_nanos() as u64
    }

    fn rec(&mut self, f: u32) -> &mut FnRecord {
        let i = f as usize;
        if self.records.len() <= i {
            self.records.resize(i + 1, FnRecord::default());
        }
        &mut self.records[i]
    }

    /// The profile of function `f`: zero when it never ran while profiling was on.
    pub fn record(&self, f: FuncRef) -> FnRecord {
        self.records.get(f.0 as usize).copied().unwrap_or_default()
    }

    /// Every function slot with a record, and the record: a slot that held a function the
    /// collector freed reads all zero.
    pub fn records(&self) -> impl Iterator<Item = (FuncRef, &FnRecord)> {
        self.records
            .iter()
            .enumerate()
            .filter(|(_, r)| r.calls != 0 || r.time != 0 || r.total != 0)
            .map(|(i, r)| (FuncRef(i as u32), r))
    }

    /// 3.3.5's `luaC_timereset`: every count and time back to zero; the depth and the start of a
    /// running span stay.
    pub fn reset(&mut self) {
        for r in &mut self.records {
            r.calls = 0;
            r.time = 0;
            r.total = 0;
        }
    }

    /// Drop the frames at or above `level` that left without a return: an error unwound them.
    /// The topmost had no call outstanding; each below it had one, which is abandoned.
    pub(crate) fn unwind(&mut self, level: usize) {
        let mut topmost = true;
        while let Some(f) = self.stack.last().copied() {
            if (f.level as usize) < level {
                break;
            }
            self.stack.pop();
            if !topmost && !f.native {
                let r = self.rec(f.func);
                r.depth -= 1;
            }
            topmost = false;
        }
    }

    /// Function `f` was called into frame `level`. A `tail` call replaced the Lua frame at that
    /// level, which ends that frame's last segment, as 3.3.5's `OP_TAILCALL` does.
    pub(crate) fn call(&mut self, f: FuncRef, native: bool, level: usize, tail: bool) {
        let now = self.now();
        let mut replaced = false;
        if tail {
            self.unwind(level + 1);
            if let Some(top) = self.stack.last().copied() {
                if top.level as usize == level && !top.native {
                    self.stack.pop();
                    let r = self.rec(top.func);
                    r.time += now - top.last;
                    if r.depth == 0 {
                        r.total += now - top.last;
                    }
                    replaced = true;
                }
            }
        }
        self.unwind(level);
        if !replaced {
            if let Some(caller) = self.stack.last().copied().filter(|c| !c.native) {
                // `OP_CALL`: the caller's segment ends and its call is outstanding.
                let r = self.rec(caller.func);
                r.time += now - caller.last;
                r.depth += 1;
                if r.depth == 1 {
                    r.start = now;
                    r.total += now - caller.last;
                }
                self.stack.last_mut().unwrap().last = now;
            }
        }
        self.rec(f.0).calls += 1;
        self.stack.push(Shadow {
            func: f.0,
            level: level as u32,
            native,
            last: now,
            call_start: now,
            done: false,
        });
    }

    /// The frame at `level` returned.
    pub(crate) fn ret(&mut self, level: usize) {
        let now = self.now();
        self.unwind(level + 1);
        match self.stack.last() {
            Some(top) if top.level as usize == level => {}
            // The call began before profiling did.
            _ => return,
        }
        let f = self.stack.pop().unwrap();
        let r = self.rec(f.func);
        if f.native {
            if !f.done {
                r.time += now - f.call_start;
                r.total += now - f.call_start;
            }
        } else {
            r.time += now - f.last;
            if r.depth == 0 {
                r.total += now - f.last;
            }
        }
        if let Some(caller) = self.stack.last().copied().filter(|c| !c.native) {
            let r = self.rec(caller.func);
            r.depth -= 1;
            if r.depth == 0 {
                r.total += now - r.start;
            }
            self.stack.last_mut().unwrap().last = now;
        }
    }

    /// A coroutine is swapped in or out: the shadow in effect becomes `other`'s.
    pub(crate) fn switch(&mut self, other: &mut Vec<Shadow>) {
        std::mem::swap(&mut self.stack, other);
    }

    /// `OnResume`: every frame of the coroutine resumed starts a new segment, so its time
    /// suspended is no one's.
    pub(crate) fn resumed(&mut self) {
        let now = self.now();
        for f in &mut self.stack {
            f.last = now;
        }
    }

    /// `OnYield`: the yield's own call ends as its coroutine yields, not when it is resumed.
    pub(crate) fn yielded(&mut self) {
        let now = self.now();
        let Some(f) = self.stack.last().copied() else {
            return;
        };
        if !f.native || f.done {
            return;
        }
        let r = self.rec(f.func);
        r.time += now - f.call_start;
        r.total += now - f.call_start;
        self.stack.last_mut().unwrap().done = true;
    }

    /// A collection ran: frames no longer on the VM's list leave, and the record of every
    /// function slot `live` says is free is cleared, so a function that takes the slot starts
    /// from nothing.
    pub(crate) fn collected(&mut self, frames: usize, live: impl Fn(u32) -> bool) {
        self.unwind(frames);
        for (i, r) in self.records.iter_mut().enumerate() {
            if *r != FnRecord::default() && !live(i as u32) {
                *r = FnRecord::default();
            }
        }
    }
}
