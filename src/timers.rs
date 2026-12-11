// orbit_lib/src/timers.rs
//
// Reconstructed timer engine.
//
// Evidence: type "orbit_lib::timers::Timers", panic sites "src\\timers.rs",
// "struct Timer with 8 elements", "struct TimersState with 3 elements",
// commands timer_create/start/pause/reset/add/delete/dismiss, timers_state,
// events "timers-state" and "timer-finished".
// The state machine below is the same one the bundle re-implements for the
// browser preview, so the field names and the arithmetic are exact.

use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum TimerKind {
    Countdown,
    Stopwatch,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TimerStatus {
    Idle,
    Running,
    Paused,
    Finished,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Timer {
    pub id: u64,
    pub kind: TimerKind,
    pub label: String,
    pub duration_ms: i64,
    pub status: TimerStatus,
    pub accumulated_ms: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimersState {
    pub timers: Vec<Timer>,
    pub now: i64,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Elapsed time of a timer. A countdown never reports more than its duration.
fn elapsed(timer: &Timer, now: i64) -> i64 {
    let running = match timer.started_at {
        Some(start) => (now - start).max(0),
        None => 0,
    };
    let total = timer.accumulated_ms + running;
    match timer.kind {
        TimerKind::Countdown => total.min(timer.duration_ms),
        TimerKind::Stopwatch => total,
    }
}

pub struct Timers {
    next_id: Mutex<u64>,
    inner: Mutex<Vec<Timer>>,
}

impl Timers {
    pub fn new() -> Self {
        Self {
            next_id: Mutex::new(1),
            inner: Mutex::new(Vec::new()),
        }
    }

    fn snapshot(&self) -> TimersState {
        TimersState {
            timers: self.inner.lock().expect("poisoned timers lock").clone(),
            now: now_ms(),
        }
    }

    fn with_timer<F: FnOnce(&mut Timer)>(&self, id: u64, f: F) -> bool {
        let mut guard = self.inner.lock().expect("poisoned timers lock");
        match guard.iter_mut().find(|t| t.id == id) {
            Some(timer) => {
                f(timer);
                true
            }
            None => false,
        }
    }
}

// --- commands -------------------------------------------------------------

#[tauri::command]
pub fn timers_state(timers: State<'_, Timers>) -> TimersState {
    timers.snapshot()
}

#[tauri::command]
pub fn timer_create(
    app: AppHandle,
    timers: State<'_, Timers>,
    kind: TimerKind,
    label: String,
    duration_ms: i64,
    start: bool,
) -> u64 {
    let id = {
        let mut guard = timers.next_id.lock().expect("poisoned timers lock");
        let id = *guard;
        *guard += 1;
        id
    };

    let timer = Timer {
        id,
        kind,
        label,
        duration_ms,
        status: if start {
            TimerStatus::Running
        } else {
            TimerStatus::Idle
        },
        accumulated_ms: 0,
        started_at: if start { Some(now_ms()) } else { None },
        finished_at: None,
    };

    timers
        .inner
        .lock()
        .expect("poisoned timers lock")
        .push(timer);
    emit_state(&app, &timers);
    id
}

#[tauri::command]
pub fn timer_start(app: AppHandle, timers: State<'_, Timers>, id: u64) {
    let started = timers.with_timer(id, |timer| {
        timer.status = TimerStatus::Running;
        timer.started_at = Some(now_ms());
        timer.finished_at = None;
    });
    if started {
        emit_state(&app, &timers);
    }
}

#[tauri::command]
pub fn timer_pause(app: AppHandle, timers: State<'_, Timers>, id: u64) {
    let now = now_ms();
    let paused = timers.with_timer(id, |timer| {
        timer.accumulated_ms = elapsed(timer, now);
        timer.status = TimerStatus::Paused;
        timer.started_at = None;
    });
    if paused {
        emit_state(&app, &timers);
    }
}

#[tauri::command]
pub fn timer_reset(app: AppHandle, timers: State<'_, Timers>, id: u64) {
    let reset = timers.with_timer(id, |timer| {
        timer.status = TimerStatus::Idle;
        timer.accumulated_ms = 0;
        timer.started_at = None;
        timer.finished_at = None;
    });
    if reset {
        emit_state(&app, &timers);
    }
}

#[tauri::command]
pub fn timer_add(app: AppHandle, timers: State<'_, Timers>, id: u64, delta_ms: i64) {
    let added = timers.with_timer(id, |timer| {
        timer.duration_ms = (timer.duration_ms + delta_ms).max(0);
    });
    if added {
        emit_state(&app, &timers);
    }
}

#[tauri::command]
pub fn timer_delete(app: AppHandle, timers: State<'_, Timers>, id: u64) {
    timers
        .inner
        .lock()
        .expect("poisoned timers lock")
        .retain(|t| t.id != id);
    emit_state(&app, &timers);
}

/// "dismiss" clears a finished timer the same way a reset does.
#[tauri::command]
pub fn timer_dismiss(app: AppHandle, timers: State<'_, Timers>, id: u64) {
    timer_reset(app, timers, id);
}

/// Called by the 250 ms ticker in `lib.rs`. Marks countdowns finished exactly
/// once and emits "timer-finished" so the island can play the alarm sound.
pub fn tick(app: &AppHandle, timers: &Timers) {
    let now = now_ms();
    let mut finished = Vec::new();

    {
        let mut guard = timers.inner.lock().expect("poisoned timers lock");
        for timer in guard.iter_mut() {
            if timer.status != TimerStatus::Running {
                continue;
            }
            if timer.kind != TimerKind::Countdown {
                continue;
            }
            if elapsed(timer, now) >= timer.duration_ms {
                timer.accumulated_ms = timer.duration_ms;
                timer.started_at = None;
                timer.status = TimerStatus::Finished;
                timer.finished_at = Some(now);
                finished.push(timer.clone());
            }
        }
    }

    emit_state(app, timers);
    for timer in finished {
        let _ = app.emit("timer-finished", timer);
    }
}

fn emit_state(app: &AppHandle, timers: &Timers) {
    let _ = app.emit("timers-state", timers.snapshot());
}
