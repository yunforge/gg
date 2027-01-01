//! 等待 AI 返回时的转圈动画：只写 stderr，仅终端启用，Drop 时擦除。

use std::io::{self, IsTerminal, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const FRAME_INTERVAL: Duration = Duration::from_millis(80);
const CLEAR_LINE: &str = "\r\x1b[2K";
const FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

pub struct Spinner {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    active: bool,
}

impl Spinner {
    pub fn start(label: impl Into<String>, enabled: bool) -> Self {
        if !enabled {
            return Self {
                stop: Arc::new(AtomicBool::new(true)),
                handle: None,
                active: false,
            };
        }
        let label = label.into();
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            let started = Instant::now();
            let mut stderr = io::stderr();
            let mut index = 0usize;
            while !worker_stop.load(Ordering::Relaxed) {
                let frame = FRAMES[index % FRAMES.len()];
                let _ = write!(
                    stderr,
                    "{CLEAR_LINE}{}",
                    frame_text(frame, &label, started.elapsed())
                );
                let _ = stderr.flush();
                index += 1;
                thread::sleep(FRAME_INTERVAL);
            }
        });
        Self {
            stop,
            handle: Some(handle),
            active: true,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// 停止动画并擦除该行。
    pub fn stop(&mut self) {
        if !self.active {
            return;
        }
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let mut stderr = io::stderr();
        let _ = write!(stderr, "{CLEAR_LINE}");
        let _ = stderr.flush();
        self.active = false;
    }
}

impl Drop for Spinner {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 是否适合显示动画：stderr 是终端，且不是 `TERM=dumb`。
pub fn stderr_supports_animation() -> bool {
    io::stderr().is_terminal()
        && std::env::var("TERM")
            .map(|term| term != "dumb")
            .unwrap_or(true)
}

fn frame_text(frame: char, label: &str, elapsed: Duration) -> String {
    format!("{frame} {label} [{}s]", elapsed.as_secs())
}
