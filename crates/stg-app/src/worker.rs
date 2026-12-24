//! Runs generation off the UI thread so the window stays responsive.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use stg_core::generator::Stats;
use stg_core::{Params, export, generate};

use crate::viewport::Drawable;

pub enum Outcome {
    Preview {
        job: u64,
        params: Params,
        result: Result<(Drawable, Stats), String>,
        took: Duration,
    },
    Exported {
        path: PathBuf,
        result: Result<Stats, String>,
        took: Duration,
    },
}

pub struct Worker {
    tx: Sender<Outcome>,
    rx: Receiver<Outcome>,
    next_job: u64,
    /// Most recent preview job; older results are dropped.
    pub latest: u64,
    pub previews_running: usize,
    pub exports_running: usize,
}

impl Default for Worker {
    fn default() -> Self {
        Self::new()
    }
}

impl Worker {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            next_job: 0,
            latest: 0,
            previews_running: 0,
            exports_running: 0,
        }
    }

    pub fn busy(&self) -> bool {
        self.previews_running > 0 || self.exports_running > 0
    }

    pub fn preview(&mut self, params: Params, ctx: &eframe::egui::Context) {
        self.next_job += 1;
        let job = self.next_job;
        self.latest = job;
        self.previews_running += 1;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let start = Instant::now();
            let result = generate(&params).map(|g| (Drawable::new(&g.mesh), g.stats));
            let _ = tx.send(Outcome::Preview {
                job,
                params,
                result,
                took: start.elapsed(),
            });
            ctx.request_repaint();
        });
    }

    /// Regenerate at `params.resolution` and write the mesh plus a `.toml`
    /// sidecar with the exact parameters.
    pub fn export(&mut self, params: Params, path: PathBuf, ctx: &eframe::egui::Context) {
        self.exports_running += 1;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let start = Instant::now();
            let result = (|| {
                let g = generate(&params)?;
                let name = format!("stg seed {}", params.seed);
                export::write_file(&g.mesh, &path, &name).map_err(|e| e.to_string())?;
                let text = toml::to_string_pretty(&params).map_err(|e| e.to_string())?;
                std::fs::write(path.with_extension("toml"), text).map_err(|e| e.to_string())?;
                Ok(g.stats)
            })();
            let _ = tx.send(Outcome::Exported {
                path,
                result,
                took: start.elapsed(),
            });
            ctx.request_repaint();
        });
    }

    pub fn poll(&mut self) -> Vec<Outcome> {
        let out: Vec<Outcome> = self.rx.try_iter().collect();
        for o in &out {
            match o {
                Outcome::Preview { .. } => self.previews_running -= 1,
                Outcome::Exported { .. } => self.exports_running -= 1,
            }
        }
        out
    }
}
