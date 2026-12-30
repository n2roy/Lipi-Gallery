use crate::db::GalleryDb;
use crate::decoder;
use crate::models::{MediaType, ThumbState};
use crossbeam_channel::{unbounded, Receiver, Sender};
use lru::LruCache;
use parking_lot::{Condvar, Mutex};
use std::collections::{HashSet, VecDeque};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const MAX_GPU_THUMB_TEXTURES: usize = 480;
const MAX_HIGH_QUEUE: usize = 256;

#[derive(Debug, Clone)]
pub struct ThumbJob {
    pub id: i64,
    pub path: String,
    pub media_type: MediaType,
    pub ext: String,
    pub display_needed: bool,
}

pub enum ThumbResult {
    Ready {
        id: i64,
        color_image: egui::ColorImage,
        orig_w: u32,
        orig_h: u32,
        duration_ms: u64,
        date_taken_secs: i64,
        orientation: u8,
        camera_model: Option<String>,
        newly_generated: bool,
    },
    Failed {
        id: i64,
    },
}

/// Single-source-of-truth queue shared between UI and thumbnail workers.
/// Eliminates out-of-sync `in_flight` leaks when high-priority queues evict stale items
/// or when background prewarm jobs scroll into view while active.
pub(crate) struct SharedQueue {
    pub(crate) high: VecDeque<ThumbJob>,
    pub(crate) high_set: HashSet<i64>,
    pub(crate) low: VecDeque<ThumbJob>,
    pub(crate) low_set: HashSet<i64>,
    pub(crate) active: HashSet<i64>,
    /// Items currently active or queued that the UI wants delivered once finished.
    pub(crate) display_wanted: HashSet<i64>,
    /// Items already sent on `result_tx` but not yet drained by `poll_results()`.
    pub(crate) result_pending: HashSet<i64>,
}

impl SharedQueue {
    pub(crate) fn new() -> Self {
        Self {
            high: VecDeque::new(),
            high_set: HashSet::new(),
            low: VecDeque::new(),
            low_set: HashSet::new(),
            active: HashSet::new(),
            display_wanted: HashSet::new(),
            result_pending: HashSet::new(),
        }
    }

    pub(crate) fn request_visible(
        &mut self,
        id: i64,
        path: &str,
        media_type: MediaType,
        ext: &str,
    ) -> bool {
        // Already awaiting UI upload from result channel.
        if self.result_pending.contains(&id) {
            return false;
        }
        // Currently being processed by a worker (possibly as a background prewarm job):
        // mark `display_wanted` so the worker sends the decoded thumbnail to the UI when done!
        if self.active.contains(&id) {
            self.display_wanted.insert(id);
            return false;
        }
        // Already queued in high-priority visible queue.
        if self.high_set.contains(&id) {
            self.display_wanted.insert(id);
            return false;
        }

        // Upgrade from low-priority queue if present, or enqueue fresh at the back of high.
        self.display_wanted.insert(id);
        self.high.push_back(ThumbJob {
            id,
            path: path.to_string(),
            media_type,
            ext: ext.to_string(),
            display_needed: true,
        });
        self.high_set.insert(id);

        // If scrolled very fast, evict oldest queued visible requests so current screen loads first.
        // Because membership lives solely in `high_set`/`display_wanted`, evicted items are NEVER
        // stuck permanently and will automatically re-enqueue if scrolled back into view!
        while self.high.len() > MAX_HIGH_QUEUE {
            if let Some(dropped) = self.high.pop_front() {
                self.high_set.remove(&dropped.id);
                if !self.active.contains(&dropped.id) && !self.result_pending.contains(&dropped.id) {
                    self.display_wanted.remove(&dropped.id);
                }
            }
        }
        true
    }

    pub(crate) fn pop_next(&mut self) -> Option<ThumbJob> {
        while let Some(mut job) = self.high.pop_front() {
            self.high_set.remove(&job.id);
            if self.active.insert(job.id) {
                job.display_needed = true;
                return Some(job);
            }
        }
        while let Some(job) = self.low.pop_front() {
            self.low_set.remove(&job.id);
            if self.active.insert(job.id) {
                return Some(job);
            }
        }
        None
    }

    pub(crate) fn should_deliver_to_ui(&mut self, job_display_needed: bool, id: i64) -> bool {
        let wanted = self.display_wanted.remove(&id);
        job_display_needed || wanted
    }

    pub(crate) fn mark_result_sent(&mut self, id: i64) {
        self.result_pending.insert(id);
    }

    pub(crate) fn finish(&mut self, id: i64) {
        self.active.remove(&id);
        self.display_wanted.remove(&id);
    }

    pub(crate) fn clear_tracking(&mut self) {
        self.high.clear();
        self.high_set.clear();
        self.low.clear();
        self.low_set.clear();
        self.display_wanted.clear();
        self.result_pending.clear();
    }

    pub(crate) fn clear_ids(&mut self, ids: &[i64]) {
        for id in ids {
            self.display_wanted.remove(id);
            self.result_pending.remove(id);
        }
    }
}

pub struct ThumbService {
    queue: Arc<(Mutex<SharedQueue>, Condvar)>,
    priority_folder: Arc<Mutex<Option<String>>>,
    shutdown: Arc<AtomicBool>,
    pub result_rx: Receiver<ThumbResult>,
    pub texture_cache: LruCache<i64, egui::TextureHandle>,
    failed_ui: HashSet<i64>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl ThumbService {
    pub fn start(db_path: PathBuf, requested_workers: usize, egui_ctx: egui::Context) -> Self {
        let worker_count = if requested_workers > 0 {
            requested_workers.clamp(1, 8)
        } else {
            let cpus = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4);
            (cpus / 2).clamp(2, 4)
        };

        let queue = Arc::new((Mutex::new(SharedQueue::new()), Condvar::new()));
        let priority_folder = Arc::new(Mutex::new(None::<String>));
        let shutdown = Arc::new(AtomicBool::new(false));
        let (result_tx, result_rx) = unbounded::<ThumbResult>();

        let mut workers = Vec::with_capacity(worker_count);
        for idx in 0..worker_count {
            let q = Arc::clone(&queue);
            let pf = Arc::clone(&priority_folder);
            let sd = Arc::clone(&shutdown);
            let tx = result_tx.clone();
            let dbp = db_path.clone();
            let ctx = egui_ctx.clone();
            let is_bg_feeder = idx == 0;

            let handle = std::thread::Builder::new()
                .name(format!("lipi-thumb-{idx}"))
                .spawn(move || {
                    worker_loop(dbp, q, pf, sd, tx, ctx, is_bg_feeder);
                })
                .expect("failed to spawn thumbnail worker");
            workers.push(handle);
        }

        Self {
            queue,
            priority_folder,
            shutdown,
            result_rx,
            texture_cache: LruCache::new(NonZeroUsize::new(MAX_GPU_THUMB_TEXTURES).unwrap()),
            failed_ui: HashSet::new(),
            workers,
        }
    }

    /// Prioritize background thumbnail generation for HEIC/HEIF and all media in this folder + subfolders.
    pub fn set_priority_folder(&mut self, folder: Option<String>) {
        let mut guard = self.priority_folder.lock();
        if *guard != folder {
            *guard = folder;
            drop(guard);
            let (lock, cv) = &*self.queue;
            let mut q = lock.lock();
            q.low.clear();
            q.low_set.clear();
            cv.notify_all();
        }
    }

    /// Fetch texture if in GPU LRU cache, otherwise queue high-priority visible load.
    pub fn get_or_request(
        &mut self,
        id: i64,
        path: &str,
        media_type: MediaType,
        ext: &str,
        thumb_state: ThumbState,
    ) -> Option<&egui::TextureHandle> {
        if self.texture_cache.contains(&id) {
            return self.texture_cache.get(&id);
        }
        if thumb_state == ThumbState::Failed || self.failed_ui.contains(&id) {
            return None;
        }
        let (lock, cv) = &*self.queue;
        let enqueued = lock.lock().request_visible(id, path, media_type, ext);
        if enqueued {
            cv.notify_one();
        }
        None
    }

    /// Drain ready thumbnail images from workers and upload to bounded GPU LRU cache.
    /// Returns metadata updates for the UI's in-memory `MediaItem` list.
    #[allow(clippy::type_complexity)]
    pub fn poll_results(
        &mut self,
        ctx: &egui::Context,
    ) -> Vec<(i64, ThumbState, u32, u32, u64, i64, u8, Option<String>)> {
        let mut updates = Vec::new();
        let mut uploaded = 0usize;
        let mut drained_ids = Vec::new();

        // Upload up to 24 textures per frame for snappy grid population with smooth frame pacing.
        while uploaded < 24 {
            let Ok(res) = self.result_rx.try_recv() else {
                break;
            };
            match res {
                ThumbResult::Ready {
                    id,
                    color_image,
                    orig_w,
                    orig_h,
                    duration_ms,
                    date_taken_secs,
                    orientation,
                    camera_model,
                    newly_generated,
                } => {
                    drained_ids.push(id);
                    self.failed_ui.remove(&id);
                    let handle = ctx.load_texture(
                        format!("t_{id}"),
                        color_image,
                        egui::TextureOptions::LINEAR,
                    );
                    self.texture_cache.put(id, handle);
                    uploaded += 1;
                    if newly_generated {
                        updates.push((
                            id,
                            ThumbState::Ready,
                            orig_w,
                            orig_h,
                            duration_ms,
                            date_taken_secs,
                            orientation,
                            camera_model,
                        ));
                    }
                }
                ThumbResult::Failed { id } => {
                    drained_ids.push(id);
                    self.failed_ui.insert(id);
                    updates.push((id, ThumbState::Failed, 0, 0, 0, 0, 0, None));
                }
            }
        }

        if !drained_ids.is_empty() {
            let (lock, _) = &*self.queue;
            let mut q = lock.lock();
            for id in drained_ids {
                q.result_pending.remove(&id);
            }
        }

        if uploaded > 0 {
            ctx.request_repaint();
        }
        updates
    }

    pub fn invalidate_ids(&mut self, ids: &[i64]) {
        for &id in ids {
            self.texture_cache.pop(&id);
            self.failed_ui.remove(&id);
        }
        let (lock, _) = &*self.queue;
        lock.lock().clear_ids(ids);
    }

    pub fn clear_cache(&mut self) {
        self.texture_cache.clear();
        self.failed_ui.clear();
        let (lock, _) = &*self.queue;
        lock.lock().clear_tracking();
    }

    pub fn gpu_cached_count(&self) -> usize {
        self.texture_cache.len()
    }
}

impl Drop for ThumbService {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        let (_, cv) = &*self.queue;
        cv.notify_all();
        for h in self.workers.drain(..) {
            let _ = h.join();
        }
    }
}

fn worker_loop(
    db_path: PathBuf,
    queue: Arc<(Mutex<SharedQueue>, Condvar)>,
    priority_folder: Arc<Mutex<Option<String>>>,
    shutdown: Arc<AtomicBool>,
    result_tx: Sender<ThumbResult>,
    egui_ctx: egui::Context,
    is_bg_feeder: bool,
) {
    let db = match GalleryDb::open_with_cache_kb(&db_path, 2000) {
        Ok(d) => d,
        Err(_) => return,
    };

    while !shutdown.load(Ordering::Relaxed) {
        let job = {
            let (lock, cv) = &*queue;
            let mut q = lock.lock();
            if q.high.is_empty() && q.low.is_empty() {
                if is_bg_feeder {
                    drop(q);
                    let pf = priority_folder.lock().clone();
                    let pending = db.pending_thumb_ids_prioritized(64, pf.as_deref());
                    q = lock.lock();
                    for (id, path, media_type, ext) in pending {
                        if !q.low_set.contains(&id)
                            && !q.high_set.contains(&id)
                            && !q.active.contains(&id)
                        {
                            q.low_set.insert(id);
                            q.low.push_back(ThumbJob {
                                id,
                                path,
                                media_type,
                                ext,
                                display_needed: false,
                            });
                        }
                    }
                    if q.high.is_empty() && q.low.is_empty() {
                        cv.wait_for(&mut q, Duration::from_secs(2));
                    }
                } else {
                    cv.wait_for(&mut q, Duration::from_secs(2));
                }
            }
            q.pop_next()
        };

        let Some(job) = job else {
            continue;
        };

        let finish_job = |q: &Arc<(Mutex<SharedQueue>, Condvar)>, id: i64| {
            let (lock, _) = &**q;
            lock.lock().finish(id);
        };

        // Step 1: fast check in our SQLite index cache.
        if let Some((jpeg_bytes, _tw, _th)) = db.load_thumbnail(job.id) {
            let deliver = {
                let (lock, _) = &*queue;
                lock.lock()
                    .should_deliver_to_ui(job.display_needed, job.id)
            };
            if deliver {
                if let Some(color_image) = decoder::decode_jpeg_to_color_image(&jpeg_bytes) {
                    {
                        let (lock, _) = &*queue;
                        lock.lock().mark_result_sent(job.id);
                    }
                    if result_tx
                        .send(ThumbResult::Ready {
                            id: job.id,
                            color_image,
                            orig_w: 0,
                            orig_h: 0,
                            duration_ms: 0,
                            date_taken_secs: 0,
                            orientation: 0,
                            camera_model: None,
                            newly_generated: false,
                        })
                        .is_err()
                    {
                        let (lock, _) = &*queue;
                        lock.lock().result_pending.remove(&job.id);
                    }
                    egui_ctx.request_repaint();
                    finish_job(&queue, job.id);
                    continue;
                }
                // Cached blob couldn't decode — fall through to regenerate it from disk.
            } else {
                finish_job(&queue, job.id);
                continue;
            }
        }

        // Step 2: generate thumbnail & persist into our single SQLite index file.
        let path = Path::new(&job.path);
        match decoder::generate_thumbnail(path, job.media_type, &job.ext) {
            Ok(generated) => {
                let _ = db.save_thumbnail_and_meta(
                    job.id,
                    &generated.jpeg_bytes,
                    generated.thumb_w,
                    generated.thumb_h,
                    generated.orig_w,
                    generated.orig_h,
                    generated.duration_ms,
                    generated.date_taken_secs,
                    generated.orientation,
                    generated.camera_model.as_deref(),
                );
                let deliver = {
                    let (lock, _) = &*queue;
                    lock.lock()
                        .should_deliver_to_ui(job.display_needed, job.id)
                };
                if deliver {
                    {
                        let (lock, _) = &*queue;
                        lock.lock().mark_result_sent(job.id);
                    }
                    if result_tx
                        .send(ThumbResult::Ready {
                            id: job.id,
                            color_image: generated.color_image,
                            orig_w: generated.orig_w,
                            orig_h: generated.orig_h,
                            duration_ms: generated.duration_ms,
                            date_taken_secs: generated.date_taken_secs,
                            orientation: generated.orientation,
                            camera_model: generated.camera_model,
                            newly_generated: true,
                        })
                        .is_err()
                    {
                        let (lock, _) = &*queue;
                        lock.lock().result_pending.remove(&job.id);
                    }
                    egui_ctx.request_repaint();
                } else {
                    // Gently yield on background-only thumbnail prewarming.
                    std::thread::sleep(Duration::from_millis(4));
                }
            }
            Err(err) => {
                // Never permanently poison the DB when the codec binary itself was simply missing.
                if !err.contains("FFmpeg not found") {
                    let _ = db.mark_thumb_failed(job.id);
                }
                let deliver = {
                    let (lock, _) = &*queue;
                    lock.lock()
                        .should_deliver_to_ui(job.display_needed, job.id)
                };
                if deliver {
                    {
                        let (lock, _) = &*queue;
                        lock.lock().mark_result_sent(job.id);
                    }
                    if result_tx.send(ThumbResult::Failed { id: job.id }).is_err() {
                        let (lock, _) = &*queue;
                        lock.lock().result_pending.remove(&job.id);
                    }
                    egui_ctx.request_repaint();
                }
            }
        }

        finish_job(&queue, job.id);
    }
}
