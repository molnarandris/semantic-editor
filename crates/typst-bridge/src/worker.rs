//! Background compilation. A few threads, each with its own [`BridgeWorld`],
//! take block jobs from one queue in order (so results may arrive out of
//! order: each carries its generation); a newer job for the same block
//! replaces a queued older one. Results go to a caller-supplied callback,
//! which the GUI uses to hop back onto its main loop. This crate knows
//! nothing about GTK.
//!
//! Renders are cached in memory by source, width and scale; renders of jobs
//! marked `persist` (diagrams, raw Typst) also on disk.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use model::NodeId;

use crate::TYPST_VERSION;
use crate::compile::{Around, Raster, block_document, compile_located, render_page};
use crate::counters::{self, CounterState, LabelTarget};
use crate::disk_cache::DiskCache;
use crate::layout::{BlockLayout, RawLayout, raw_layout};
use crate::serialize::SpanMap;
use crate::world::BridgeWorld;

/// Maximum number of cached renders before the cache is emptied.
const CACHE_CAPACITY: usize = 256;

#[derive(Clone, Debug)]
pub struct CompileJob {
    pub block: NodeId,
    /// Increases with every edit of the block; results carry it back so the
    /// caller can ignore stale ones.
    pub generation: u64,
    /// Header and counter code compiled around the snippet.
    pub around: Around,
    pub snippet: String,
    pub map: SpanMap,
    pub width_pt: f64,
    /// Zoom × device scale factor.
    pub pixel_per_pt: f64,
    /// Keep the render in the disk cache too (slow blocks).
    pub persist: bool,
    /// One-off render (e.g. a zoomed preview): not added to any cache, so renders
    /// at arbitrary scales do not pile up.
    pub transient: bool,
}

#[derive(Clone, Debug)]
pub struct Rendered {
    pub raster: Arc<Raster>,
    pub layout: BlockLayout,
    pub pixel_per_pt: f64,
    /// Counter values at the end of the block, if `around` asked for them.
    pub end_state: Option<CounterState>,
    /// What the labels the block defines point to, if `around` asked.
    pub targets: Vec<LabelTarget>,
}

#[derive(Debug)]
pub struct CompileResult {
    /// Who submitted the job (see [`Worker::submit_as`]).
    pub owner: u64,
    pub block: NodeId,
    pub generation: u64,
    pub outcome: Result<Rendered, Vec<String>>,
    /// On failure, for each error: where it happened in the snippet (byte
    /// offset); `None` if not there (an error in the header).
    pub error_at: Vec<Option<usize>>,
    /// Compile + render time; zero on a cache hit.
    pub elapsed: Duration,
}

/// At most this many compile threads (one fewer than the cores, so the
/// GUI keeps one): each has its own world (fonts, sources).
const MAX_THREADS: usize = 4;

/// What the compile threads share.
struct Shared {
    queue: Mutex<Queue>,
    /// Signalled when a job is queued or the worker stops.
    ready: Condvar,
    cache: Mutex<HashMap<u64, Cached>>,
    disk: Option<DiskCache>,
    compiles: AtomicUsize,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<(u64, CompileJob)>,
    stopped: bool,
}

/// Handle to the compile threads. Dropping it stops them.
pub struct Worker {
    shared: Arc<Shared>,
}

impl Worker {
    /// Start the compile threads. `disk_cache` is a directory for persisted
    /// renders (`None`: memory only).
    pub fn spawn(
        disk_cache: Option<PathBuf>,
        deliver: impl Fn(CompileResult) + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            ready: Condvar::new(),
            cache: Mutex::default(),
            disk: disk_cache.and_then(DiskCache::open),
            compiles: AtomicUsize::new(0),
        });
        let deliver = Arc::new(deliver);
        let cores = thread::available_parallelism().map_or(2, |n| n.get());
        for i in 0..(cores - 1).clamp(1, MAX_THREADS) {
            let (shared, deliver) = (shared.clone(), deliver.clone());
            thread::Builder::new()
                .name(format!("typst-compile-{i}"))
                .spawn(move || run(&shared, &*deliver))
                .expect("spawn compile thread");
        }
        Self { shared }
    }

    /// Number of actual compiles so far (cache hits do not count).
    pub fn compiles(&self) -> usize {
        self.shared.compiles.load(Ordering::Relaxed)
    }

    pub fn submit(&self, job: CompileJob) {
        self.submit_as(0, job);
    }

    /// Submit a job for `owner`, one of several editors sharing the thread:
    /// its result carries the owner back, and only that owner's queued job
    /// for the same block is replaced.
    pub fn submit_as(&self, owner: u64, job: CompileJob) {
        let mut queue = self.shared.queue.lock().unwrap();
        enqueue(&mut queue.jobs, (owner, job));
        self.shared.ready.notify_one();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.queue.lock().unwrap().stopped = true;
        self.shared.ready.notify_all();
    }
}

/// A cached compile: raster plus id-free geometry.
struct Cached {
    raster: Arc<Raster>,
    raw: Arc<RawLayout>,
}

/// Bumped when the geometry extracted from a render changes, so layouts
/// cached on disk by older builds are not reused. 2: generated text (an
/// equation's number) no longer counts as the nodes after its element's start.
/// 3: the end state's values are Typst source (theorem states chained).
/// 4: label targets carry the heading counter and theorem states there.
/// 5: what another file (a package) draws is no node's.
/// 6: the text Typst makes (numbers, "Lemma 3.") is kept, for the label pop-up.
/// 7: label targets carry their number as shown ("4.3"), not only the counter.
const LAYOUT_VERSION: u32 = 7;

fn cache_key(job: &CompileJob) -> u64 {
    let mut h = DefaultHasher::new();
    LAYOUT_VERSION.hash(&mut h);
    job.around.hash(&mut h);
    job.snippet.hash(&mut h);
    job.width_pt.to_bits().hash(&mut h);
    job.pixel_per_pt.to_bits().hash(&mut h);
    TYPST_VERSION.hash(&mut h);
    h.finish()
}

/// Queue a job, replacing a queued job of the same owner for the same block.
fn enqueue(queue: &mut VecDeque<(u64, CompileJob)>, (owner, job): (u64, CompileJob)) {
    match queue
        .iter_mut()
        .find(|(o, j)| *o == owner && j.block == job.block)
    {
        Some((_, old)) if old.generation <= job.generation => *old = job,
        Some(_) => {}
        None => queue.push_back((owner, job)),
    }
}

/// One compile thread: the next queued job, until the worker stops.
fn run(shared: &Shared, deliver: &dyn Fn(CompileResult)) {
    let mut world = BridgeWorld::new();
    let disk = &shared.disk;
    loop {
        let (owner, job) = {
            let mut queue = shared.queue.lock().unwrap();
            loop {
                if queue.stopped {
                    return;
                }
                if let Some(job) = queue.jobs.pop_front() {
                    break job;
                }
                queue = shared.ready.wait(queue).unwrap();
            }
        };

        let key = cache_key(&job);
        let start = Instant::now();
        let mut elapsed = Duration::ZERO;
        let mut error_at = vec![];
        let on_disk = || {
            let disk = disk.as_ref().filter(|_| job.persist)?;
            let (raster, raw) = disk.load(key)?;
            Some((Arc::new(raster), Arc::new(raw)))
        };
        let hit = shared
            .cache
            .lock()
            .unwrap()
            .get(&key)
            .map(|c| (c.raster.clone(), c.raw.clone()));
        let outcome = match hit {
            Some(hit) => Ok(hit),
            None => {
                let result = match on_disk() {
                    Some(hit) => Ok(hit),
                    None => {
                        shared.compiles.fetch_add(1, Ordering::Relaxed);
                        let result =
                            catch_unwind(AssertUnwindSafe(|| compile_job(&mut world, &job)))
                                .unwrap_or_else(|_| {
                                    Err((vec!["internal compiler panic".into()], vec![]))
                                })
                                .map_err(|(errors, at)| {
                                    error_at = at;
                                    errors
                                });
                        elapsed = start.elapsed();
                        if let (Ok((raster, raw)), Some(disk)) = (&result, &disk)
                            && job.persist
                        {
                            disk.store(key, raster.clone(), raw.clone());
                        }
                        result
                    }
                };
                result.inspect(|(raster, raw)| {
                    if job.transient {
                        return;
                    }
                    let mut cache = shared.cache.lock().unwrap();
                    if cache.len() >= CACHE_CAPACITY {
                        cache.clear();
                    }
                    cache.insert(
                        key,
                        Cached {
                            raster: raster.clone(),
                            raw: raw.clone(),
                        },
                    );
                })
            }
        };
        let outcome = outcome.map(|(raster, raw)| Rendered {
            raster,
            layout: raw.resolve(&job.map),
            pixel_per_pt: job.pixel_per_pt,
            end_state: raw.end_state.clone(),
            targets: raw.targets.clone(),
        });
        deliver(CompileResult {
            owner,
            block: job.block,
            generation: job.generation,
            outcome,
            error_at,
            elapsed,
        });

        if shared.queue.lock().unwrap().jobs.is_empty() {
            // Drop memoized results that haven't been used for a while.
            typst::comemo::evict(30);
        }
    }
}

/// The messages of a failed compile, and where each happened in the
/// snippet ([`CompileResult::error_at`]).
type Failure = (Vec<String>, Vec<Option<usize>>);

fn compile_job(
    world: &mut BridgeWorld,
    job: &CompileJob,
) -> Result<(Arc<Raster>, Arc<RawLayout>), Failure> {
    let (src, offset) = block_document(&job.around, &job.snippet, job.width_pt);
    world.set_files(job.around.files.clone());
    let snippet = offset..offset + job.snippet.len();
    let doc = compile_located(world, &src).map_err(|errors| {
        let at = errors
            .iter()
            .map(|e| {
                e.at.iter()
                    .find(|a| snippet.contains(a))
                    .map(|a| a - offset)
            })
            .collect();
        (errors.into_iter().map(|e| e.message).collect(), at)
    })?;
    let page = doc
        .pages()
        .first()
        .ok_or_else(|| (vec!["no page".to_string()], vec![]))?;
    let raster = render_page(page, job.pixel_per_pt);
    let mut raw = raw_layout(world, page, offset);
    raw.end_state = counters::end_state(&doc);
    raw.targets = counters::label_targets(&doc);
    Ok((Arc::new(raster), Arc::new(raw)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serialize_block;
    use model::Document;
    use std::sync::mpsc;

    fn job(block: NodeId, generation: u64, snippet: &str) -> CompileJob {
        CompileJob {
            block,
            generation,
            around: Around::default(),
            snippet: snippet.into(),
            map: SpanMap::default(),
            width_pt: 200.0,
            pixel_per_pt: 1.0,
            persist: false,
            transient: false,
        }
    }

    /// Persisted renders survive a new worker (an app restart): no compile.
    #[test]
    fn disk_cache_serves_persisted_renders() {
        let dir = std::env::temp_dir().join(format!("sem-disk-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut d = Document::empty();
        let g = d.diagram("circle((0, 0))\nline((0, 0), (2, 1))");
        let (snippet, map) = serialize_block(&g);
        let job = CompileJob {
            map,
            persist: true,
            transient: false,
            ..job(g.id, 1, &snippet)
        };
        let mut layouts = vec![];
        for round in 0..2 {
            let (tx, rx) = mpsc::channel();
            let worker = Worker::spawn(Some(dir.clone()), move |r| tx.send(r).unwrap());
            worker.submit(job.clone());
            let result = rx.recv_timeout(Duration::from_secs(60)).unwrap();
            let rendered = result.outcome.expect("diagram renders");
            assert!(rendered.raster.width > 0);
            layouts.push(rendered.layout);
            assert_eq!(
                worker.compiles(),
                if round == 0 { 1 } else { 0 },
                "round {round}"
            );
            // Written on the writer thread: wait for it.
            let written = || {
                std::fs::read_dir(&dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|e| e.path().extension().is_some_and(|x| x == "json"))
            };
            let start = Instant::now();
            while !written() && start.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        assert_eq!(layouts[0], layouts[1]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A newer job replaces a queued one of the same owner and block; the
    /// same block id of another owner (another editor) is another job.
    #[test]
    fn enqueue_replaces_superseded_jobs() {
        let mut q = VecDeque::new();
        enqueue(&mut q, (0, job(NodeId(1), 1, "a")));
        enqueue(&mut q, (0, job(NodeId(2), 1, "b")));
        enqueue(&mut q, (7, job(NodeId(1), 1, "other")));
        enqueue(&mut q, (0, job(NodeId(1), 3, "c")));
        enqueue(&mut q, (0, job(NodeId(1), 2, "stale")));
        let got: Vec<_> = q
            .iter()
            .map(|(o, j)| (*o, j.block.0, j.generation, j.snippet.as_str()))
            .collect();
        assert_eq!(got, [(0, 1, 3, "c"), (0, 2, 1, "b"), (7, 1, 1, "other")]);
    }

    #[test]
    fn worker_compiles_reports_errors_and_caches() {
        let (tx, rx) = mpsc::channel();
        let worker = Worker::spawn(None, move |r| tx.send(r).unwrap());
        let mut d = Document::empty();
        let x = d.ident("x");
        let xid = x.id;
        let block = d.display(vec![x]);
        let (snippet, map) = serialize_block(&block);
        let ok = CompileJob {
            map,
            ..job(block.id, 1, &snippet)
        };
        let recv = || rx.recv_timeout(Duration::from_secs(30)).unwrap();
        worker.submit(ok.clone());
        let first = recv();
        let rendered = first.outcome.as_ref().unwrap();
        assert!(rendered.layout.box_of(xid).is_some());
        assert!(rendered.raster.width >= 200);

        worker.submit(job(NodeId(99), 1, "#nonsense()"));
        worker.submit(CompileJob {
            generation: 2,
            ..ok
        });
        let mut results = [recv(), recv()];
        results.sort_by_key(|r| r.block);
        assert_eq!(results[0].generation, 2);
        assert!(results[0].outcome.is_ok());
        assert_eq!(results[0].elapsed, Duration::ZERO, "cache hit");
        assert!(results[1].outcome.is_err());
    }
}
