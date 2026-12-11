//! Ring buffer of log lines for the page's log panel. The page asks for lines after the last
//! sequence number it has seen.

use std::cell::RefCell;
use std::collections::VecDeque;

use serde_json::{json, Value};

const CAP: usize = 500;

struct Line {
    seq: u32,
    level: &'static str,
    msg: String,
}

#[derive(Default)]
struct Log {
    next: u32,
    lines: VecDeque<Line>,
}

thread_local! {
    static LOG: RefCell<Log> = RefCell::new(Log::default());
}

/// Appends a line. Levels used: "info", "warn".
pub fn push(level: &'static str, msg: impl Into<String>) {
    LOG.with(|l| {
        let mut l = l.borrow_mut();
        l.next += 1;
        let seq = l.next;
        if l.lines.len() == CAP {
            l.lines.pop_front();
        }
        l.lines.push_back(Line { seq, level, msg: msg.into() });
    });
}

/// JSON array of {seq, level, msg} with seq greater than `seq`.
pub fn since(seq: u32) -> Value {
    LOG.with(|l| {
        let l = l.borrow();
        let rows: Vec<Value> = l
            .lines
            .iter()
            .filter(|line| line.seq > seq)
            .map(|line| json!({ "seq": line.seq, "level": line.level, "msg": line.msg }))
            .collect();
        Value::Array(rows)
    })
}
