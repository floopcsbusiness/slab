//! The line to Steam. At the other end is a small program that only runs while it is needed.
#[path = "../../../steam/src/wire.rs"]
pub mod wire;

use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use wire::{Ask, Tell};

#[derive(Default)]
pub struct Steam {
    line: Option<(ChildStdin, Receiver<Tell>)>,
    /// Requests without an answer.
    pub open: usize,
}

impl Steam {
    pub fn is_open(&self) -> bool {
        self.line.is_some()
    }

    fn start(&mut self, ctx: &egui::Context) -> formats::Result<()> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("slab-steam.exe");
        const NO_WINDOW: u32 = 0x0800_0000;
        let made = Command::new(&exe).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(NO_WINDOW).spawn();
        let mut child = made.map_err(|e| format!("{} could not be started: {e}", exe.display()))?;
        let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else { return Err("no line to Steam".into()) };
        let ((tell, told), ctx) = (channel(), ctx.clone());
        std::thread::spawn(move || {
            for l in BufReader::new(from).lines().map_while(Result::ok) {
                let Ok(t) = serde_json::from_str::<Tell>(&l) else { continue };
                if tell.send(t).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
            let _ = tell.send(Tell::Failed("The connection to Steam ended".into()));
            ctx.request_repaint();
            let _ = child.wait();
        });
        self.line = Some((to, told));
        Ok(())
    }

    pub fn ask(&mut self, ctx: &egui::Context, a: &Ask) -> formats::Result<()> {
        if self.line.is_none() {
            self.open = 0;
            self.start(ctx)?;
        }
        let Some((to, _)) = &mut self.line else { return Ok(()) };
        let mut text = serde_json::to_string(a).map_err(|e| e.to_string())?;
        text.push('\n');
        self.open += 1;
        // When this fails, what was read last says why.
        let _ = to.write_all(text.as_bytes());
        Ok(())
    }

    pub fn take(&mut self) -> Vec<Tell> {
        let Some((_, told)) = &self.line else { return Vec::new() };
        let mut all = Vec::new();
        while let Ok(t) = told.try_recv() {
            let last = matches!(t, Tell::Failed(_));
            if matches!(t, Tell::Found { .. } | Tell::Missed { .. } | Tell::Wrong { .. }) || matches!(t, Tell::Have { have: wire::Have::Waiting | wire::Have::No, .. }) {
                self.open = self.open.saturating_sub(1);
            }
            all.push(t);
            if last {
                self.end();
                break;
            }
        }
        all
    }

    /// Ends the other program. Steam goes on with downloads by itself.
    pub fn end(&mut self) {
        self.line = None;
        self.open = 0;
    }
}
