use crate::config::{self, ExclusionMatcher};
use crate::db::GalleryDb;
use crate::models::{
    extract_drive, extract_folder_info, AppSettings, MediaItem, ScanProgress, ScannedFileEntry,
};
use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;

#[derive(Debug)]
pub enum ScanCommand {
    UpdateSettings(AppSettings),
    ForceRescan,
    Shutdown,
}

enum ScanOutcome {
    Completed,
    Shutdown,
    UpdateSettings(AppSettings),
    Rescan,
}

#[derive(Debug)]
pub enum ScanEvent {
    Progress(ScanProgress),
    ItemsAdded(Vec<MediaItem>),
    ItemsUpdated(Vec<MediaItem>),
    ItemsRemoved(Vec<i64>),
    ScanComplete {
        added: u64,
        updated: u64,
        removed: u64,
        total_found: u64,
        completed_unix: i64,
    },
    NotifyError(String),
}

pub struct ScannerHandle {
    pub cmd_tx: Sender<ScanCommand>,
    pub event_rx: Receiver<ScanEvent>,
    _thread: std::thread::JoinHandle<()>,
}

impl ScannerHandle {
    pub fn start(
        db_path: PathBuf,
        initial_settings: AppSettings,
        egui_ctx: egui::Context,
    ) -> Self {
        let (cmd_tx, cmd_rx) = unbounded::<ScanCommand>();
        let (event_tx, event_rx) = unbounded::<ScanEvent>();

        let thread = std::thread::Builder::new()
            .name("lipi-scanner".into())
            .spawn(move || {
                run_scanner_loop(db_path, initial_settings, cmd_rx, event_tx, egui_ctx);
            })
            .expect("failed to spawn scanner thread");

        Self {
            cmd_tx,
            event_rx,
            _thread: thread,
        }
    }

    pub fn send(&self, cmd: ScanCommand) {
        let _ = self.cmd_tx.send(cmd);
    }
}

fn system_time_to_unix(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Avoid indexing TypeScript `.ts` source files as MPEG-TS videos by checking sync byte 0x47.
fn is_real_media_file(path: &Path, ext: &str) -> bool {
    if ext != "ts" {
        return true;
    }
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 377];
    let n = f.read(&mut buf).unwrap_or(0);
    if n >= 377 {
        buf[0] == 0x47 && buf[188] == 0x47 && buf[376] == 0x47
    } else if n >= 189 {
        buf[0] == 0x47 && buf[188] == 0x47
    } else {
        false
    }
}

fn build_scanned_entry(path: &Path, matcher: &ExclusionMatcher) -> Option<ScannedFileEntry> {
    if matcher.is_path_excluded(path, false) {
        return None;
    }
    let (media_type, ext) = config::classify_path(path)?;
    if !is_real_media_file(path, &ext) {
        return None;
    }

    if matcher.skip_hidden_files
        && let Some((is_hidden, is_system, _)) = config::path_attributes(path)
        && (is_hidden || is_system)
    {
        return None;
    }

    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let size_bytes = meta.len();
    if matcher.min_file_size_bytes > 0 && size_bytes < matcher.min_file_size_bytes {
        return None;
    }

    let mtime_secs = meta.modified().map(system_time_to_unix).unwrap_or(0);
    let ctime_secs = meta
        .created()
        .map(system_time_to_unix)
        .unwrap_or(mtime_secs);
    let path_str = path.to_string_lossy().to_string();
    let drive = extract_drive(&path_str);
    let (folder, folder_name) = extract_folder_info(path);
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

    Some(ScannedFileEntry {
        path: path_str,
        drive,
        folder,
        folder_name,
        file_name,
        ext,
        media_type,
        size_bytes,
        mtime_secs,
        ctime_secs,
    })
}

fn collect_scan_roots(settings: &AppSettings, matcher: &ExclusionMatcher) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for drive in config::discover_drives() {
        if matcher.is_drive_disabled(&drive.root) {
            continue;
        }
        let key = crate::models::normalize_path_key(&drive.root);
        if seen.insert(key) {
            roots.push(PathBuf::from(drive.root));
        }
    }

    for inc in &settings.extra_include_folders {
        let p = PathBuf::from(inc);
        if p.is_dir() {
            let key = crate::models::normalize_path_key(inc);
            if seen.insert(key) {
                roots.push(p);
            }
        }
    }

    roots
}

fn setup_watcher(
    roots: &[PathBuf],
    raw_tx: Sender<notify::Result<Event>>,
) -> Option<RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(raw_tx).ok()?;
    for root in roots {
        let _ = watcher.watch(root, RecursiveMode::Recursive);
    }
    Some(watcher)
}

fn run_scanner_loop(
    db_path: PathBuf,
    mut settings: AppSettings,
    cmd_rx: Receiver<ScanCommand>,
    event_tx: Sender<ScanEvent>,
    egui_ctx: egui::Context,
) {
    let mut db = match GalleryDb::open(&db_path) {
        Ok(d) => d,
        Err(e) => {
            let _ = event_tx.send(ScanEvent::NotifyError(format!("Index DB open failed: {e}")));
            return;
        }
    };

    let mut matcher = ExclusionMatcher::from_settings(&settings);
    let (fs_tx, fs_rx) = bounded::<notify::Result<Event>>(4096);
    let mut roots = collect_scan_roots(&settings, &matcher);
    let mut _watcher = setup_watcher(&roots, fs_tx.clone());

    let mut pending_fs_paths: HashMap<PathBuf, Instant> = HashMap::new();
    let mut last_full_scan = Instant::now() - Duration::from_secs(3600);
    let mut should_scan = true;

    loop {
        if should_scan {
            should_scan = false;
            last_full_scan = Instant::now();
            match run_full_scan(
                &mut db,
                &settings,
                &matcher,
                &roots,
                &cmd_rx,
                &event_tx,
                &egui_ctx,
            ) {
                ScanOutcome::Completed => {}
                ScanOutcome::Shutdown => break,
                ScanOutcome::Rescan => {
                    should_scan = true;
                    continue;
                }
                ScanOutcome::UpdateSettings(new_settings) => {
                    settings = new_settings;
                    let _ = db.save_settings(&settings);
                    matcher = ExclusionMatcher::from_settings(&settings);
                    if let Ok(removed) = db.prune_excluded(&matcher)
                        && !removed.is_empty()
                    {
                        let _ = event_tx.send(ScanEvent::ItemsRemoved(removed));
                        egui_ctx.request_repaint();
                    }
                    roots = collect_scan_roots(&settings, &matcher);
                    _watcher = setup_watcher(&roots, fs_tx.clone());
                    should_scan = true;
                    continue;
                }
            }
        }

        // Handle commands & filesystem watcher events with short timeout for debouncing.
        crossbeam_channel::select! {
            recv(cmd_rx) -> msg => {
                match msg {
                    Ok(ScanCommand::Shutdown) | Err(_) => break,
                    Ok(ScanCommand::ForceRescan) => {
                        should_scan = true;
                    }
                    Ok(ScanCommand::UpdateSettings(new_settings)) => {
                        settings = new_settings;
                        let _ = db.save_settings(&settings);
                        matcher = ExclusionMatcher::from_settings(&settings);
                        if let Ok(removed) = db.prune_excluded(&matcher)
                            && !removed.is_empty()
                        {
                            let _ = event_tx.send(ScanEvent::ItemsRemoved(removed));
                            egui_ctx.request_repaint();
                        }
                        roots = collect_scan_roots(&settings, &matcher);
                        _watcher = setup_watcher(&roots, fs_tx.clone());
                        should_scan = true;
                    }
                }
            }
            recv(fs_rx) -> ev => {
                if let Ok(Ok(event)) = ev {
                    match event.kind {
                        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) => {
                            let now = Instant::now();
                            for p in event.paths {
                                if !matcher.is_path_excluded(&p, p.is_dir())
                                    && config::classify_path(&p).is_some()
                                {
                                    pending_fs_paths.insert(p, now);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            default(Duration::from_millis(350)) => {
                // Flush debounced filesystem events.
                if !pending_fs_paths.is_empty() {
                    let now = Instant::now();
                    let ready: Vec<PathBuf> = pending_fs_paths
                        .iter()
                        .filter(|(_, ts)| now.duration_since(**ts) >= Duration::from_millis(450))
                        .map(|(p, _)| p.clone())
                        .collect();

                    if !ready.is_empty() {
                        let mut to_upsert = Vec::new();
                        let mut to_remove = Vec::new();
                        for p in ready {
                            pending_fs_paths.remove(&p);
                            if p.is_file() {
                                if let Some(entry) = build_scanned_entry(&p, &matcher) {
                                    to_upsert.push(entry);
                                } else {
                                    to_remove.push(p.to_string_lossy().to_string());
                                }
                            } else {
                                to_remove.push(p.to_string_lossy().to_string());
                            }
                        }

                        if !to_remove.is_empty()
                            && let Ok(removed_ids) = db.delete_by_paths(&to_remove)
                            && !removed_ids.is_empty()
                        {
                            let _ = event_tx.send(ScanEvent::ItemsRemoved(removed_ids));
                            egui_ctx.request_repaint();
                        }
                        if !to_upsert.is_empty() {
                            let scan_gen = db.get_meta_i64("scan_gen").max(1);
                            if let Ok((added, updated)) = db.upsert_files_batch(&to_upsert, scan_gen) {
                                if !added.is_empty() {
                                    let _ = event_tx.send(ScanEvent::ItemsAdded(added));
                                }
                                if !updated.is_empty() {
                                    let _ = event_tx.send(ScanEvent::ItemsUpdated(updated));
                                }
                                egui_ctx.request_repaint();
                            }
                        }
                    }
                }

                // Periodic background refresh.
                let interval = settings.bg_scan_interval_mins;
                if interval > 0 && last_full_scan.elapsed() >= Duration::from_secs(interval as u64 * 60) {
                    should_scan = true;
                }
            }
        }
    }
}

fn run_full_scan(
    db: &mut GalleryDb,
    _settings: &AppSettings,
    matcher: &ExclusionMatcher,
    roots: &[PathBuf],
    cmd_rx: &Receiver<ScanCommand>,
    event_tx: &Sender<ScanEvent>,
    egui_ctx: &egui::Context,
) -> ScanOutcome {
    let scan_gen = match db.next_scan_gen() {
        Ok(g) => g,
        Err(_) => return ScanOutcome::Completed,
    };

    let known = db.load_fingerprint_map().unwrap_or_default();
    let mut progress = ScanProgress {
        active: true,
        status_text: "Scanning drives…".to_string(),
        ..Default::default()
    };
    let _ = event_tx.send(ScanEvent::Progress(progress.clone()));
    egui_ctx.request_repaint();

    let mut upsert_batch: Vec<ScannedFileEntry> = Vec::with_capacity(256);
    let mut seen_ids_batch: Vec<i64> = Vec::with_capacity(1024);
    let mut last_report = Instant::now();
    let mut cancel_outcome: Option<ScanOutcome> = None;

    for root in roots {
        if cancel_outcome.is_some() {
            break;
        }
        let walker = WalkDir::new(root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                let depth = entry.depth();
                if depth == 0 {
                    return true;
                }
                let p = entry.path();
                if entry.file_type().is_dir() {
                    if matcher.is_path_excluded(p, true) {
                        return false;
                    }
                    if let Some((is_hidden, is_system, is_reparse)) = config::path_attributes(p) {
                        // Avoid junction / symlink loops!
                        if is_reparse {
                            return false;
                        }
                        if matcher.skip_hidden_files && (is_hidden || is_system) {
                            return false;
                        }
                    }
                    true
                } else {
                    true
                }
            });

        for entry_res in walker {
            // Check for urgent cancellation or settings update while scanning.
            if let Ok(cmd) = cmd_rx.try_recv() {
                cancel_outcome = Some(match cmd {
                    ScanCommand::Shutdown => ScanOutcome::Shutdown,
                    ScanCommand::UpdateSettings(ns) => ScanOutcome::UpdateSettings(ns),
                    ScanCommand::ForceRescan => ScanOutcome::Rescan,
                });
                break;
            }

            let entry = match entry_res {
                Ok(e) => e,
                Err(_) => continue,
            };

            let path = entry.path();
            if entry.file_type().is_dir() {
                progress.dirs_scanned += 1;
                if last_report.elapsed() >= Duration::from_millis(220) {
                    progress.current_folder = path.to_string_lossy().to_string();
                    progress.status_text = format!(
                        "Scanning {} files…",
                        progress.files_found
                    );
                    let _ = event_tx.send(ScanEvent::Progress(progress.clone()));
                    egui_ctx.request_repaint();
                    last_report = Instant::now();
                }
                continue;
            }

            if !entry.file_type().is_file() {
                continue;
            }

            let Some((media_type, ext)) = config::classify_path(path) else {
                continue;
            };
            if !is_real_media_file(path, &ext) {
                continue;
            }
            if matcher.is_path_excluded(path, false) {
                continue;
            }

            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let size_bytes = meta.len();
            if matcher.min_file_size_bytes > 0 && size_bytes < matcher.min_file_size_bytes {
                continue;
            }
            let mtime_secs = meta.modified().map(system_time_to_unix).unwrap_or(0);
            let path_str = path.to_string_lossy().to_string();
            let path_key = path_str.to_ascii_lowercase();

            progress.files_found += 1;

            if let Some(&(id, old_size, old_mtime)) = known.get(&path_key)
                && old_size == size_bytes
                && old_mtime == mtime_secs
            {
                seen_ids_batch.push(id);
                if seen_ids_batch.len() >= 1000 {
                    let _ = db.mark_seen_batch(&seen_ids_batch, scan_gen);
                    seen_ids_batch.clear();
                }
                continue;
            }

            if matcher.skip_hidden_files
                && let Some((is_hidden, is_system, _)) = config::path_attributes(path)
                && (is_hidden || is_system)
            {
                continue;
            }

            let ctime_secs = meta.created().map(system_time_to_unix).unwrap_or(mtime_secs);
            let drive = extract_drive(&path_str);
            let (folder, folder_name) = extract_folder_info(path);
            let file_name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();

            upsert_batch.push(ScannedFileEntry {
                path: path_str,
                drive,
                folder,
                folder_name,
                file_name,
                ext,
                media_type,
                size_bytes,
                mtime_secs,
                ctime_secs,
            });

            if upsert_batch.len() >= 200 {
                if let Ok((added, updated)) = db.upsert_files_batch(&upsert_batch, scan_gen) {
                    progress.files_added += added.len() as u64;
                    progress.files_updated += updated.len() as u64;
                    if !added.is_empty() {
                        let _ = event_tx.send(ScanEvent::ItemsAdded(added));
                    }
                    if !updated.is_empty() {
                        let _ = event_tx.send(ScanEvent::ItemsUpdated(updated));
                    }
                    egui_ctx.request_repaint();
                }
                upsert_batch.clear();
            }
        }
    }

    if !seen_ids_batch.is_empty() {
        let _ = db.mark_seen_batch(&seen_ids_batch, scan_gen);
    }
    if !upsert_batch.is_empty()
        && let Ok((added, updated)) = db.upsert_files_batch(&upsert_batch, scan_gen)
    {
        progress.files_added += added.len() as u64;
        progress.files_updated += updated.len() as u64;
        if !added.is_empty() {
            let _ = event_tx.send(ScanEvent::ItemsAdded(added));
        }
        if !updated.is_empty() {
            let _ = event_tx.send(ScanEvent::ItemsUpdated(updated));
        }
    }

    if let Some(outcome) = cancel_outcome {
        return outcome;
    }

    let mut removed_count = 0u64;
    if let Ok(removed_ids) = db.prune_unseen(scan_gen) {
        removed_count = removed_ids.len() as u64;
        progress.files_removed = removed_count;
        if !removed_ids.is_empty() {
            let _ = event_tx.send(ScanEvent::ItemsRemoved(removed_ids));
        }
    }

    let completed_unix = chrono::Utc::now().timestamp();
    let _ = db.set_meta_i64("last_scan_unix", completed_unix);

    progress.active = false;
    progress.current_folder.clear();
    progress.last_completed_unix = completed_unix;
    progress.status_text = format!(
        "Up to date · {} items",
        progress.files_found
    );
    let _ = event_tx.send(ScanEvent::Progress(progress.clone()));
    let _ = event_tx.send(ScanEvent::ScanComplete {
        added: progress.files_added,
        updated: progress.files_updated,
        removed: removed_count,
        total_found: progress.files_found,
        completed_unix,
    });
    egui_ctx.request_repaint();
    ScanOutcome::Completed
}
