//! Runs generation off the UI thread so the window stays responsive.
//!
//! A preview comes in two steps: first a rough draft, in a fraction of the time,
//! then the shape at full detail. Once a draft is on screen, a newer preview
//! doesn't wait for the full detail of the one before, which is given up on.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use stg_core::generator::{Stats, realise};
use stg_core::model::{Found, Model};
use stg_core::{Params, export, generate};

use crate::drawable::Drawable;

/// A draft that took less than this isn't shown: the full detail won't be long,
/// and going from one to the other so soon would only flicker.
const QUICK: Duration = Duration::from_millis(15);
/// How much coarser a draft is.
const ROUGH: f32 = 2.0;
/// How many triangles of finished previews to remember, all together. Takes
/// about 25 bytes each.
const REMEMBERED: usize = 4_000_000;

pub enum Outcome {
    /// The full detail is still to come.
    Draft {
        params: Params,
        mesh: Arc<Drawable>,
        stats: Stats,
    },
    Preview {
        params: Params,
        result: Result<(Arc<Drawable>, Stats), String>,
        took: Duration,
    },
    /// An imported shape has been read.
    Opened {
        path: PathBuf,
        result: Result<(Model, Found), String>,
    },
    Exported {
        path: PathBuf,
        /// The voxel size asked for, mm.
        resolution: f32,
        /// The stats, and how many triangles there were before simplifying.
        result: Result<(Stats, usize), String>,
        took: Duration,
    },
}

/// A preview that's being made.
struct Running {
    job: u64,
    /// Its draft is done and handed over.
    drafted: bool,
}

struct Finished {
    params: Params,
    mesh: Arc<Drawable>,
    stats: Stats,
    took: Duration,
}

pub struct Worker {
    /// Outcomes, with the number of the job for previews.
    tx: Sender<(u64, Outcome)>,
    rx: Receiver<(u64, Outcome)>,
    /// The preview that's wanted. Threads working on any other give up.
    wanted: Arc<AtomicU64>,
    running: Option<Running>,
    /// The latest previews, newest last, to go back to at once.
    finished: Vec<Finished>,
    exports_running: usize,
    opening: usize,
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
            wanted: Arc::default(),
            running: None,
            finished: Vec::new(),
            exports_running: 0,
            opening: 0,
        }
    }

    pub fn busy(&self) -> bool {
        self.running.is_some() || self.exporting() || self.opening > 0
    }

    pub fn exporting(&self) -> bool {
        self.exports_running > 0
    }

    /// Whether a new preview should wait, as there's nothing to show yet for
    /// the one before. Without that, dragging a slider would show nothing at
    /// all until it stops.
    pub fn must_wait(&self) -> bool {
        self.running.as_ref().is_some_and(|r| !r.drafted)
    }

    /// Give up on the preview that's being made.
    pub fn stop_preview(&mut self) {
        self.wanted.fetch_add(1, Ordering::Relaxed);
        self.running = None;
    }

    /// Start on a preview, instead of any that's still being made.
    pub fn preview(&mut self, params: Params, ctx: &eframe::egui::Context) {
        let job = self.wanted.fetch_add(1, Ordering::Relaxed) + 1;
        self.running = Some(Running {
            job,
            drafted: false,
        });
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        let send = move |outcome| {
            let _ = tx.send((job, outcome));
            ctx.request_repaint();
        };
        if let Some(i) = self.finished.iter().position(|f| f.params == params) {
            let f = self.finished.remove(i);
            send(Outcome::Preview {
                params,
                result: Ok((f.mesh.clone(), f.stats)),
                took: f.took,
            });
            return;
        }
        let wanted = self.wanted.clone();
        thread::spawn(move || {
            let start = Instant::now();
            let stop = || wanted.load(Ordering::Relaxed) != job;
            let made = unless_it_panics(|| {
                let shape = params.build()?;
                let rough = draft(&params);
                // If the draft goes wrong, the full detail may still be fine.
                if let Some(Ok((mesh, stats))) = realise(&rough, &shape, &stop)
                    && start.elapsed() > QUICK
                {
                    send(Outcome::Draft {
                        params: params.clone(),
                        mesh: Arc::new(Drawable::new(&mesh)),
                        stats,
                    });
                }
                realise(&params, &shape, &stop)
                    .map(|made| made.map(|(mesh, stats)| (Arc::new(Drawable::new(&mesh)), stats)))
                    .transpose()
            });
            // Otherwise it was stopped, and a newer one has taken over.
            if let Some(result) = made.transpose() {
                send(Outcome::Preview {
                    params,
                    result,
                    took: start.elapsed(),
                });
            }
        });
    }

    /// Read a shape to apply the style to.
    pub fn open(&mut self, path: PathBuf, ctx: &eframe::egui::Context) {
        self.opening += 1;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let result = unless_it_panics(|| Model::open(&path));
            let _ = tx.send((0, Outcome::Opened { path, result }));
            ctx.request_repaint();
        });
    }

    /// Regenerate at `params.resolution`, simplify to within `tolerance` mm, and
    /// write the mesh plus a `.toml` sidecar with the exact parameters.
    pub fn export(
        &mut self,
        params: Params,
        tolerance: f32,
        path: PathBuf,
        ctx: &eframe::egui::Context,
    ) {
        self.exports_running += 1;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let start = Instant::now();
            let result = unless_it_panics(|| write(&params, tolerance, &path));
            let outcome = Outcome::Exported {
                path,
                resolution: params.resolution,
                result,
                took: start.elapsed(),
            };
            let _ = tx.send((0, outcome));
            ctx.request_repaint();
        });
    }

    /// What's come in since the last time. Leaves out previews that have been
    /// overtaken by a newer one.
    pub fn poll(&mut self) -> Vec<Outcome> {
        let mut out = Vec::new();
        for (job, outcome) in self.rx.try_iter() {
            let current = self.running.as_mut().filter(|r| r.job == job);
            match &outcome {
                Outcome::Exported { .. } => self.exports_running -= 1,
                Outcome::Opened { .. } => self.opening -= 1,
                Outcome::Draft { .. } => match current {
                    Some(running) => running.drafted = true,
                    None => continue,
                },
                Outcome::Preview {
                    params,
                    result,
                    took,
                } => {
                    if current.is_none() {
                        continue;
                    }
                    self.running = None;
                    if let Ok((mesh, stats)) = result {
                        self.finished.push(Finished {
                            params: params.clone(),
                            mesh: mesh.clone(),
                            stats: *stats,
                            took: *took,
                        });
                    }
                }
            }
            out.push(outcome);
        }
        let mut total: usize = self.finished.iter().map(|f| f.stats.triangles).sum();
        while total > REMEMBERED && !self.finished.is_empty() {
            total -= self.finished.remove(0).stats.triangles;
        }
        out
    }
}

/// Settings for a rough version of the same shape. Finding hard edges and thin
/// tips takes most of the time, and hardly shows at this size.
fn draft(params: &Params) -> Params {
    Params {
        resolution: params.resolution * ROUGH,
        sharp_edges: false,
        min_tip: 0.0,
        ..params.clone()
    }
}

fn write(params: &Params, tolerance: f32, path: &Path) -> Result<(Stats, usize), String> {
    let mut g = generate(params)?;
    let before = g.stats.triangles;
    g.simplify(tolerance);
    let name = format!("stg seed {}", params.seed);
    export::write_file(&g.mesh, path, &name).map_err(|e| e.to_string())?;
    let text = toml::to_string_pretty(params).map_err(|e| e.to_string())?;
    std::fs::write(path.with_extension("toml"), text).map_err(|e| e.to_string())?;
    Ok((g.stats, before))
}

/// Turns a crash into an error, so that the app doesn't wait forever.
fn unless_it_panics<T>(job: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(job)).unwrap_or_else(|panic| {
        let why = message(&*panic);
        Err(format!("something went wrong inside the app ({why})"))
    })
}

fn message(panic: &(dyn Any + Send)) -> &str {
    let text = panic.downcast_ref::<String>().map(String::as_str);
    text.or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("no details")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything up to the next finished preview.
    fn wait(w: &mut Worker) -> Vec<Outcome> {
        let start = Instant::now();
        let mut all = Vec::new();
        while !matches!(all.last(), Some(Outcome::Preview { .. })) {
            assert!(start.elapsed().as_secs() < 60, "nothing came");
            all.append(&mut w.poll());
            thread::sleep(Duration::from_millis(1));
        }
        all
    }

    fn seed(seed: u64) -> Params {
        Params {
            seed,
            resolution: 1.5,
            ..Default::default()
        }
    }

    fn finished(all: &[Outcome]) -> (&Params, &Arc<Drawable>) {
        match all.last() {
            Some(Outcome::Preview {
                params,
                result: Ok((mesh, _)),
                ..
            }) => (params, mesh),
            _ => panic!("no preview"),
        }
    }

    #[test]
    fn only_the_newest_preview_is_finished() {
        let (mut w, ctx) = (Worker::new(), Default::default());
        for i in 1..=5 {
            w.preview(seed(i), &ctx);
        }
        let all = wait(&mut w);
        for o in &all {
            if let Outcome::Draft { params, .. } | Outcome::Preview { params, .. } = o {
                assert_eq!(params.seed, 5);
            }
        }
        assert!(!w.busy());
        thread::sleep(Duration::from_millis(300));
        assert!(w.poll().is_empty(), "an old one still came in");
    }

    #[test]
    fn going_back_gives_the_same_mesh_at_once() {
        let (mut w, ctx) = (Worker::new(), Default::default());
        w.preview(seed(1), &ctx);
        let first = wait(&mut w);
        w.preview(seed(2), &ctx);
        wait(&mut w);
        w.preview(seed(1), &ctx);
        let again = w.poll();
        assert!(Arc::ptr_eq(finished(&first).1, finished(&again).1));
    }

    #[test]
    fn opens_shapes() {
        let (mut w, ctx) = (Worker::new(), Default::default());
        let path = std::env::temp_dir().join(format!("stg-open-{}.stl", std::process::id()));
        let shape = generate(&Params {
            resolution: 4.0,
            ..Default::default()
        });
        export::write_file(&shape.unwrap().mesh, &path, "test").unwrap();
        let mut open = |path: &Path| {
            w.open(path.into(), &ctx);
            assert!(w.busy());
            let start = Instant::now();
            loop {
                assert!(start.elapsed().as_secs() < 60, "nothing came");
                if let Some(Outcome::Opened { result, .. }) = w.poll().pop() {
                    assert!(!w.busy());
                    return result;
                }
                thread::sleep(Duration::from_millis(1));
            }
        };
        let (model, found) = open(&path).unwrap();
        assert_eq!(model.file, path);
        assert!((found.size.z - 120.0).abs() < 1.0);
        assert!(open(Path::new("missing.stl")).is_err());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_crash_becomes_an_error() {
        let e = unless_it_panics::<()>(|| panic!("number {}", 7)).unwrap_err();
        assert!(e.contains("number 7"), "{e}");
    }
}
