use crate::models::{
    format_bytes, format_date_bucket, format_duration_ms, AppSettings, DriveInfo, GroupMode,
    MediaItem, MediaType,
};
use crate::theme::{self, Icon};
use crate::thumbs::ThumbService;
use egui::{
    Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum GridAction {
    OpenViewer { item_idx: usize },
    ToggleFavorite { id: i64 },
    SelectItem { id: i64, toggle: bool, range: bool },
    EnterFolder { folder: String },
    OpenInExplorer { path: String },
    CopyPath { path: String },
    CopyImage { path: String, ext: String },
    DeleteItem { id: i64, path: String },
    ZoomDelta { delta_px: f32 },
}

#[derive(Debug, Clone)]
enum LayoutRow {
    DriveHeader {
        key: String,
        title: String,
        subtitle: String,
        count: usize,
        total_bytes: u64,
        collapsed: bool,
        y: f32,
        h: f32,
    },
    FolderHeader {
        key: String,
        name: String,
        full_path: String,
        count: usize,
        collapsed: bool,
        y: f32,
        h: f32,
    },
    DateHeader {
        title: String,
        count: usize,
        y: f32,
        h: f32,
    },
    TileRow {
        start: usize,
        end: usize,
        y: f32,
        h: f32,
    },
    FolderCardRow {
        start: usize,
        end: usize,
        y: f32,
        h: f32,
    },
    Spacer,
}

#[derive(Debug, Clone)]
struct FolderCardInfo {
    folder: Arc<str>,
    folder_name: Arc<str>,
    drive: Arc<str>,
    cover_item_idx: usize,
    count: usize,
    total_bytes: u64,
}

#[derive(Default)]
pub struct GridState {
    collapsed_drives: HashSet<String>,
    collapsed_folders: HashSet<String>,
    last_selected_id: Option<i64>,
    layout_rows: Vec<LayoutRow>,
    flat_item_indices: Vec<usize>,
    folder_cards: Vec<FolderCardInfo>,
    total_height: f32,
    cache_key: u64,
    cache_width: i32,
    cache_tile: i32,
    cache_group: Option<GroupMode>,
    cache_crop: bool,
}

impl GridState {
    pub fn invalidate(&mut self) {
        self.cache_width = -1;
    }

    pub fn last_selected_id(&self) -> Option<i64> {
        self.last_selected_id
    }

    pub fn set_last_selected_id(&mut self, id: Option<i64>) {
        self.last_selected_id = id;
    }

    pub fn visible_order(&self) -> &[usize] {
        &self.flat_item_indices
    }

    fn rebuild_layout(
        &mut self,
        items: &[MediaItem],
        filtered_indices: &[usize],
        drives: &[DriveInfo],
        settings: &AppSettings,
        content_width: f32,
        revision: u64,
    ) {
        let width_i = content_width.round() as i32;
        let tile_i = settings.tile_size.round() as i32;
        if self.cache_key == revision
            && self.cache_width == width_i
            && self.cache_tile == tile_i
            && self.cache_group == Some(settings.group_mode)
            && self.cache_crop == settings.tile_crop_square
        {
            return;
        }

        self.cache_key = revision;
        self.cache_width = width_i;
        self.cache_tile = tile_i;
        self.cache_group = Some(settings.group_mode);
        self.cache_crop = settings.tile_crop_square;
        self.layout_rows.clear();
        self.flat_item_indices.clear();
        self.folder_cards.clear();

        let gap = 6.0f32;
        let tile_w = settings.tile_size.clamp(92.0, 360.0);
        let tile_h = if settings.tile_crop_square {
            tile_w
        } else {
            (tile_w * 0.78).round()
        };
        let cols = ((content_width + gap) / (tile_w + gap)).floor().max(1.0) as usize;
        let mut y = 6.0f32;

        let push_tiles = |rows: &mut Vec<LayoutRow>,
                          flat: &mut Vec<usize>,
                          group_items: &[usize],
                          y_pos: &mut f32| {
            let start_flat = flat.len();
            flat.extend_from_slice(group_items);
            let total = group_items.len();
            let mut offset = 0usize;
            while offset < total {
                let end = (offset + cols).min(total);
                rows.push(LayoutRow::TileRow {
                    start: start_flat + offset,
                    end: start_flat + end,
                    y: *y_pos,
                    h: tile_h,
                });
                *y_pos += tile_h + gap;
                offset = end;
            }
        };

        let drive_label_map: HashMap<String, &DriveInfo> = drives
            .iter()
            .map(|d| (d.root.to_ascii_uppercase(), d))
            .collect();

        match settings.group_mode {
            GroupMode::DriveFolder => {
                let mut by_drive: BTreeMap<String, BTreeMap<String, Vec<usize>>> = BTreeMap::new();
                for &idx in filtered_indices {
                    let item = &items[idx];
                    by_drive
                        .entry(item.drive.to_string())
                        .or_default()
                        .entry(item.folder.to_string())
                        .or_default()
                        .push(idx);
                }

                for (drive_root, folders) in by_drive {
                    let drive_count: usize = folders.values().map(|v| v.len()).sum();
                    let drive_bytes: u64 = folders
                        .values()
                        .flat_map(|v| v.iter())
                        .map(|&idx| items[idx].size_bytes)
                        .sum();
                    let dkey = drive_root.to_ascii_uppercase();
                    let (title, subtitle) = if let Some(dinfo) = drive_label_map.get(&dkey) {
                        let free_s = if dinfo.free_bytes > 0 {
                            format!("{} free", format_bytes(dinfo.free_bytes))
                        } else {
                            dinfo.drive_type.clone()
                        };
                        (dinfo.display_name.clone(), free_s)
                    } else {
                        (drive_root.clone(), "Storage".to_string())
                    };
                    let d_collapsed = self.collapsed_drives.contains(&drive_root);
                    self.layout_rows.push(LayoutRow::DriveHeader {
                        key: drive_root.clone(),
                        title,
                        subtitle,
                        count: drive_count,
                        total_bytes: drive_bytes,
                        collapsed: d_collapsed,
                        y,
                        h: 48.0,
                    });
                    y += 54.0;

                    if !d_collapsed {
                        for (folder_path, mut folder_items) in folders {
                            let fname = items[folder_items[0]].folder_name.to_string();
                            let f_collapsed = self.collapsed_folders.contains(&folder_path);
                            self.layout_rows.push(LayoutRow::FolderHeader {
                                key: folder_path.clone(),
                                name: fname,
                                full_path: folder_path,
                                count: folder_items.len(),
                                collapsed: f_collapsed,
                                y,
                                h: 34.0,
                            });
                            y += 40.0;

                            if !f_collapsed {
                                push_tiles(&mut self.layout_rows, &mut self.flat_item_indices, &folder_items, &mut y);
                                folder_items.clear();
                                self.layout_rows.push(LayoutRow::Spacer);
                                y += 14.0;
                            }
                        }
                        self.layout_rows.push(LayoutRow::Spacer);
                        y += 14.0;
                    }
                }
            }
            GroupMode::Timeline => {
                let mut buckets: BTreeMap<(i32, u32), (String, Vec<usize>)> = BTreeMap::new();
                for &idx in filtered_indices {
                    let (yr, mo, label) = format_date_bucket(items[idx].effective_timestamp());
                    buckets
                        .entry((yr, mo))
                        .or_insert_with(|| (label, Vec::new()))
                        .1
                        .push(idx);
                }
                for (_key, (label, group_items)) in buckets.into_iter().rev() {
                    self.layout_rows.push(LayoutRow::DateHeader {
                        title: label,
                        count: group_items.len(),
                        y,
                        h: 40.0,
                    });
                    y += 44.0;
                    push_tiles(&mut self.layout_rows, &mut self.flat_item_indices, &group_items, &mut y);
                    self.layout_rows.push(LayoutRow::Spacer);
                    y += 18.0;
                }
            }
            GroupMode::Folders => {
                let mut map: BTreeMap<String, FolderCardInfo> = BTreeMap::new();
                for &idx in filtered_indices {
                    let item = &items[idx];
                    let entry = map.entry(item.folder.to_string()).or_insert_with(|| FolderCardInfo {
                        folder: Arc::clone(&item.folder),
                        folder_name: Arc::clone(&item.folder_name),
                        drive: Arc::clone(&item.drive),
                        cover_item_idx: idx,
                        count: 0,
                        total_bytes: 0,
                    });
                    entry.count += 1;
                    entry.total_bytes += item.size_bytes;
                }
                self.folder_cards = map.into_values().collect();
                self.folder_cards.sort_by(|a, b| b.count.cmp(&a.count));

                let card_w = (tile_w.max(160.0) * 1.15).round();
                let card_h = card_w * 0.90 + 54.0;
                let card_gap = 12.0;
                let card_cols = ((content_width + card_gap) / (card_w + card_gap))
                    .floor()
                    .max(1.0) as usize;
                let mut offset = 0usize;
                while offset < self.folder_cards.len() {
                    let end = (offset + card_cols).min(self.folder_cards.len());
                    self.layout_rows.push(LayoutRow::FolderCardRow {
                        start: offset,
                        end,
                        y,
                        h: card_h,
                    });
                    y += card_h + card_gap;
                    offset = end;
                }
            }
            GroupMode::AllMedia => {
                push_tiles(
                    &mut self.layout_rows,
                    &mut self.flat_item_indices,
                    filtered_indices,
                    &mut y,
                );
            }
        }

        self.total_height = y + 84.0;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        items: &[MediaItem],
        filtered_indices: &[usize],
        drives: &[DriveInfo],
        settings: &AppSettings,
        thumbs: &mut ThumbService,
        selected_ids: &HashSet<i64>,
        revision: u64,
    ) -> Vec<GridAction> {
        let mut actions = Vec::new();

        // Intercept Ctrl + Mouse Wheel using discrete wheel events for smooth, controlled tile resizing.
        let (ctrl_down, wheel_y) = ui.input(|i| {
            let wy: f32 = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel { unit, delta, .. } => Some(match unit {
                        egui::MouseWheelUnit::Point => delta.y,
                        egui::MouseWheelUnit::Line => delta.y * 40.0,
                        egui::MouseWheelUnit::Page => delta.y * 120.0,
                    }),
                    _ => None,
                })
                .sum();
            (i.modifiers.ctrl || i.modifiers.command, wy)
        });
        if ctrl_down && wheel_y.abs() > 0.01 && ui.ui_contains_pointer() {
            let delta = (wheel_y * 0.25).clamp(-16.0, 16.0);
            actions.push(GridAction::ZoomDelta { delta_px: delta });
        }

        if filtered_indices.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(130.0);
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
                theme::draw_icon(ui.painter(), Icon::Photos, icon_rect.center(), 42.0, theme::TEXT_MUTED);
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("No media here yet")
                        .size(20.0)
                        .strong()
                        .color(theme::TEXT_SECONDARY),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "Lipi Gallery scans your drives in the background. Try another filter or open Add / Remove Folder.",
                    )
                    .size(13.0)
                    .color(theme::TEXT_MUTED),
                );
            });
            return actions;
        }

        let content_width = (ui.available_width() - 12.0).max(200.0);
        self.rebuild_layout(items, filtered_indices, drives, settings, content_width, revision);

        let gap = 6.0f32;
        let tile_w = settings.tile_size.clamp(92.0, 360.0);
        let cols = ((content_width + gap) / (tile_w + gap)).floor().max(1.0) as usize;
        let actual_tile_w = ((content_width - gap * (cols.saturating_sub(1) as f32)) / cols as f32).max(64.0);

        let mut toggle_drive: Option<String> = None;
        let mut toggle_folder: Option<String> = None;
        let selection_active = !selected_ids.is_empty();

        egui::ScrollArea::vertical()
            .id_salt("gallery_grid_scroll")
            .auto_shrink([false, false])
            .scroll_source(egui::scroll_area::ScrollSource {
                mouse_wheel: !ctrl_down,
                ..Default::default()
            })
            .show_viewport(ui, |ui, viewport| {
                let (origin_rect, _) = ui.allocate_exact_size(
                    egui::vec2(content_width, self.total_height),
                    Sense::hover(),
                );
                let origin = origin_rect.min;
                let vis_top = viewport.top() - 260.0;
                let vis_bottom = viewport.bottom() + 260.0;

                for row in &self.layout_rows {
                    match row {
                        LayoutRow::Spacer => {}
                        LayoutRow::DriveHeader {
                            key,
                            title,
                            subtitle,
                            count,
                            total_bytes,
                            collapsed,
                            y,
                            h,
                        } => {
                            if *y + *h < vis_top || *y > vis_bottom {
                                continue;
                            }
                            let rect = Rect::from_min_size(
                                Pos2::new(origin.x, origin.y + *y),
                                Vec2::new(content_width, *h),
                            );
                            let resp = ui.allocate_rect(rect, Sense::click());
                            let bg = if resp.hovered() {
                                theme::BG_CHIP
                            } else {
                                theme::BG_SURFACE
                            };
                            ui.painter().rect_filled(rect, CornerRadius::same(16), bg);

                            // Collapse chevron + drive vector icon + title
                            let chev = if *collapsed { "▸" } else { "▾" };
                            ui.painter().text(
                                Pos2::new(rect.left() + 16.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                chev,
                                FontId::proportional(14.0),
                                theme::TEXT_MUTED,
                            );
                            theme::draw_icon(
                                ui.painter(),
                                Icon::Drive,
                                Pos2::new(rect.left() + 40.0, rect.center().y),
                                17.0,
                                theme::ACCENT,
                            );
                            ui.painter().text(
                                Pos2::new(rect.left() + 58.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                title,
                                FontId::proportional(15.5),
                                theme::TEXT_PRIMARY,
                            );

                            // Right count pill + storage metadata
                            let count_txt = format!("{count} items");
                            let pill_w = (count_txt.len() as f32 * 6.5 + 18.0).max(58.0);
                            let pill = Rect::from_center_size(
                                Pos2::new(rect.right() - pill_w * 0.5 - 12.0, rect.center().y),
                                Vec2::new(pill_w, 24.0),
                            );
                            ui.painter().rect_filled(
                                pill,
                                CornerRadius::same(12),
                                theme::BG_CHIP_HOVER,
                            );
                            ui.painter().text(
                                pill.center(),
                                Align2::CENTER_CENTER,
                                count_txt,
                                FontId::proportional(11.0),
                                theme::TEXT_SECONDARY,
                            );

                            let meta = format!("{}  ·  {subtitle}", format_bytes(*total_bytes));
                            ui.painter().text(
                                Pos2::new(pill.left() - 12.0, rect.center().y),
                                Align2::RIGHT_CENTER,
                                meta,
                                FontId::proportional(12.0),
                                theme::TEXT_MUTED,
                            );

                            if resp.clicked() {
                                toggle_drive = Some(key.clone());
                            }
                        }
                        LayoutRow::FolderHeader {
                            key,
                            name,
                            full_path,
                            count,
                            collapsed,
                            y,
                            h,
                        } => {
                            if *y + *h < vis_top || *y > vis_bottom {
                                continue;
                            }
                            let rect = Rect::from_min_size(
                                Pos2::new(origin.x + 2.0, origin.y + *y),
                                Vec2::new((content_width - 4.0).max(100.0), *h),
                            );
                            let resp = ui.allocate_rect(rect, Sense::click());
                            if resp.hovered() {
                                ui.painter().rect_filled(
                                    rect,
                                    CornerRadius::same(12),
                                    theme::BG_SURFACE,
                                );
                            }
                            let chev = if *collapsed { "▸" } else { "▾" };
                            ui.painter().text(
                                Pos2::new(rect.left() + 10.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                chev,
                                FontId::proportional(12.5),
                                theme::TEXT_MUTED,
                            );
                            theme::draw_icon(
                                ui.painter(),
                                Icon::Folder,
                                Pos2::new(rect.left() + 30.0, rect.center().y),
                                15.0,
                                theme::ACCENT,
                            );
                            ui.painter().text(
                                Pos2::new(rect.left() + 46.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                name,
                                FontId::proportional(14.0),
                                theme::TEXT_PRIMARY,
                            );

                            let count_s = format!("{count}");
                            let cw = (count_s.len() as f32 * 6.5 + 14.0).max(26.0);
                            let cpill = Rect::from_center_size(
                                Pos2::new(rect.right() - cw * 0.5 - 10.0, rect.center().y),
                                Vec2::new(cw, 20.0),
                            );
                            ui.painter().rect_filled(cpill, CornerRadius::same(10), theme::BG_CHIP);
                            ui.painter().text(
                                cpill.center(),
                                Align2::CENTER_CENTER,
                                count_s,
                                FontId::proportional(10.5),
                                theme::TEXT_SECONDARY,
                            );

                            let max_chars = ((content_width - 280.0) / 6.6).max(12.0) as usize;
                            ui.painter().text(
                                Pos2::new(cpill.left() - 10.0, rect.center().y),
                                Align2::RIGHT_CENTER,
                                truncate_left(full_path, max_chars),
                                FontId::proportional(11.5),
                                theme::TEXT_MUTED,
                            );
                            let resp = resp.on_hover_text(full_path.as_str());
                            if resp.clicked() {
                                toggle_folder = Some(key.clone());
                            }
                        }
                        LayoutRow::DateHeader { title, count, y, h } => {
                            if *y + *h < vis_top || *y > vis_bottom {
                                continue;
                            }
                            let rect = Rect::from_min_size(
                                Pos2::new(origin.x, origin.y + *y),
                                Vec2::new(content_width, *h),
                            );
                            ui.painter().text(
                                Pos2::new(rect.left() + 6.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                title,
                                FontId::proportional(17.0),
                                theme::TEXT_PRIMARY,
                            );
                            let pill_txt = format!("{count}");
                            let pw = (pill_txt.len() as f32 * 6.5 + 14.0).max(28.0);
                            let cpill = Rect::from_center_size(
                                Pos2::new(rect.right() - pw * 0.5 - 8.0, rect.center().y),
                                Vec2::new(pw, 22.0),
                            );
                            ui.painter().rect_filled(cpill, CornerRadius::same(11), theme::BG_CHIP);
                            ui.painter().text(
                                cpill.center(),
                                Align2::CENTER_CENTER,
                                pill_txt,
                                FontId::proportional(11.0),
                                theme::TEXT_SECONDARY,
                            );
                        }
                        LayoutRow::TileRow { start, end, y, h } => {
                            if *y + *h < vis_top || *y > vis_bottom {
                                continue;
                            }
                            for (col, flat_pos) in (*start..*end).enumerate() {
                                let item_idx = self.flat_item_indices[flat_pos];
                                let item = &items[item_idx];
                                let tile_rect = Rect::from_min_size(
                                    Pos2::new(
                                        origin.x + col as f32 * (actual_tile_w + gap),
                                        origin.y + *y,
                                    ),
                                    Vec2::new(actual_tile_w, *h),
                                );
                                let is_selected = selected_ids.contains(&item.id);
                                paint_tile(
                                    ui,
                                    tile_rect,
                                    item_idx,
                                    item,
                                    thumbs,
                                    settings,
                                    is_selected,
                                    selection_active,
                                    &mut actions,
                                );
                            }
                        }
                        LayoutRow::FolderCardRow { start, end, y, h } => {
                            if *y + *h < vis_top || *y > vis_bottom {
                                continue;
                            }
                            let card_w = (tile_w.max(160.0) * 1.15).round();
                            let card_gap = 12.0;
                            let card_cols = ((content_width + card_gap) / (card_w + card_gap))
                                .floor()
                                .max(1.0) as usize;
                            let actual_card_w = ((content_width - card_gap * (card_cols.saturating_sub(1) as f32))
                                / card_cols as f32)
                                .max(120.0);

                            for (col, cidx) in (*start..*end).enumerate() {
                                let card = &self.folder_cards[cidx];
                                let rect = Rect::from_min_size(
                                    Pos2::new(
                                        origin.x + col as f32 * (actual_card_w + card_gap),
                                        origin.y + *y,
                                    ),
                                    Vec2::new(actual_card_w, *h),
                                );
                                let resp = ui.allocate_rect(rect, Sense::click());
                                let bg = if resp.hovered() {
                                    theme::BG_CHIP_HOVER
                                } else {
                                    theme::BG_SURFACE
                                };
                                ui.painter().rect_filled(rect, CornerRadius::same(16), bg);
                                if resp.hovered() {
                                    ui.painter().rect_stroke(
                                        rect,
                                        CornerRadius::same(16),
                                        Stroke::new(1.5, theme::ACCENT),
                                        StrokeKind::Inside,
                                    );
                                }
                                let cover_rect = Rect::from_min_max(
                                    rect.min,
                                    Pos2::new(rect.max.x, rect.max.y - 54.0),
                                );
                                let top_corners = CornerRadius {
                                    nw: 16,
                                    ne: 16,
                                    sw: 0,
                                    se: 0,
                                };
                                ui.painter().rect_filled(
                                    cover_rect,
                                    top_corners,
                                    theme::BG_TILE_PLACEHOLDER,
                                );
                                let cover_item = &items[card.cover_item_idx];
                                if let Some(tex) = thumbs.get_or_request(
                                    cover_item.id,
                                    &cover_item.path,
                                    cover_item.media_type,
                                    &cover_item.ext,
                                    cover_item.thumb_state,
                                ) {
                                    draw_image_cover_rounded(ui, cover_rect, tex, top_corners);
                                }
                                ui.painter().text(
                                    Pos2::new(rect.left() + 12.0, rect.max.y - 34.0),
                                    Align2::LEFT_CENTER,
                                    truncate_right(&card.folder_name, 22),
                                    FontId::proportional(14.0),
                                    theme::TEXT_PRIMARY,
                                );
                                ui.painter().text(
                                    Pos2::new(rect.left() + 12.0, rect.max.y - 15.0),
                                    Align2::LEFT_CENTER,
                                    format!(
                                        "{} items  ·  {}  ·  {}",
                                        card.count,
                                        format_bytes(card.total_bytes),
                                        card.drive.trim_end_matches('\\')
                                    ),
                                    FontId::proportional(11.5),
                                    theme::TEXT_MUTED,
                                );
                                let resp = resp.on_hover_text(card.folder.as_ref());
                                if resp.clicked() {
                                    actions.push(GridAction::EnterFolder {
                                        folder: card.folder.to_string(),
                                    });
                                }
                            }
                        }
                    }
                }
            });

        if let Some(d) = toggle_drive {
            if !self.collapsed_drives.remove(&d) {
                self.collapsed_drives.insert(d);
            }
            self.invalidate();
        }
        if let Some(f) = toggle_folder {
            if !self.collapsed_folders.remove(&f) {
                self.collapsed_folders.insert(f);
            }
            self.invalidate();
        }

        actions
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_tile(
    ui: &mut egui::Ui,
    rect: Rect,
    item_idx: usize,
    item: &MediaItem,
    thumbs: &mut ThumbService,
    settings: &AppSettings,
    is_selected: bool,
    selection_active: bool,
    actions: &mut Vec<GridAction>,
) {
    let resp = ui.allocate_rect(rect, Sense::click());
    let hovered = resp.hovered();

    let outer_radius = CornerRadius::same(12);
    let draw_rect = if is_selected {
        rect.shrink(6.0)
    } else if hovered {
        rect.shrink(1.0)
    } else {
        rect
    };
    let draw_radius = if is_selected {
        CornerRadius::same(10)
    } else {
        CornerRadius::same(12)
    };

    // Soft M3 tonal backing behind selected tiles.
    if is_selected {
        ui.painter().rect_filled(rect, outer_radius, theme::ACCENT_CONTAINER);
    } else {
        ui.painter().rect_filled(draw_rect, draw_radius, theme::BG_TILE_PLACEHOLDER);
    }

    if let Some(tex) = thumbs.get_or_request(
        item.id,
        &item.path,
        item.media_type,
        &item.ext,
        item.thumb_state,
    ) {
        if settings.tile_crop_square {
            draw_image_cover_rounded(ui, draw_rect, tex, draw_radius);
        } else {
            draw_image_contain_rounded(ui, draw_rect, tex, draw_radius);
        }
    } else {
        let painter = ui.painter();
        if item.thumb_state == crate::models::ThumbState::Failed {
            painter.text(
                draw_rect.center(),
                Align2::CENTER_CENTER,
                "⚠",
                FontId::proportional(20.0),
                theme::WARNING_AMBER,
            );
        } else if item.media_type == MediaType::Video {
            theme::draw_icon(painter, Icon::Videos, draw_rect.center(), 24.0, theme::TEXT_MUTED);
        } else {
            theme::draw_icon(painter, Icon::Photos, draw_rect.center(), 22.0, theme::TEXT_MUTED);
        }
    }

    let painter = ui.painter();

    // Video center play indicator + pill duration badge.
    if item.media_type == MediaType::Video {
        let play_alpha = if hovered { 230 } else { 155 };
        let c = draw_rect.center();
        if draw_rect.width() >= 96.0 {
            painter.circle_filled(c, 19.0, Color32::from_rgba_unmultiplied(15, 16, 20, play_alpha));
            let tri = vec![
                Pos2::new(c.x - 5.0, c.y - 7.5),
                Pos2::new(c.x - 5.0, c.y + 7.5),
                Pos2::new(c.x + 8.0, c.y),
            ];
            painter.add(egui::Shape::convex_polygon(tri, Color32::WHITE, Stroke::NONE));
        }

        if settings.show_badges && item.duration_ms > 0 {
            let label = format_duration_ms(item.duration_ms);
            let pill_w = (label.len() as f32 * 6.5 + 14.0).max(38.0);
            let pill = Rect::from_min_size(
                Pos2::new(draw_rect.right() - pill_w - 7.0, draw_rect.bottom() - 24.0),
                Vec2::new(pill_w, 18.0),
            );
            painter.rect_filled(pill, CornerRadius::same(9), theme::OVERLAY_PILL);
            painter.text(
                pill.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(10.5),
                Color32::WHITE,
            );
        }
    }

    // Pill format badge for HEIC / RAW / GIF.
    if settings.show_badges {
        let badge = if item.is_heic() {
            Some("HEIC")
        } else if item.is_raw() {
            Some("RAW")
        } else if item.ext.as_ref() == "gif" {
            Some("GIF")
        } else {
            None
        };
        if let Some(txt) = badge {
            let pill = Rect::from_min_size(
                Pos2::new(draw_rect.right() - 43.0, draw_rect.top() + 7.0),
                Vec2::new(36.0, 17.0),
            );
            painter.rect_filled(pill, CornerRadius::same(9), theme::OVERLAY_PILL);
            painter.text(
                pill.center(),
                Align2::CENTER_CENTER,
                txt,
                FontId::proportional(9.5),
                theme::ACCENT_ON_CONTAINER,
            );
        }
    }

    // Top-left circular selection checkbox.
    let cb_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 8.0, rect.top() + 8.0),
        Vec2::new(22.0, 22.0),
    );
    let show_cb = hovered || is_selected || selection_active;
    let pointer_pos = ui.input(|i| i.pointer.hover_pos());
    let cb_hovered = pointer_pos.is_some_and(|p| cb_rect.expand(4.0).contains(p));
    if show_cb {
        let fill = if is_selected {
            theme::ACCENT
        } else if cb_hovered {
            Color32::from_rgba_unmultiplied(24, 26, 32, 230)
        } else {
            Color32::from_rgba_unmultiplied(15, 16, 20, 155)
        };
        painter.circle_filled(cb_rect.center(), 10.5, fill);
        if is_selected {
            painter.text(
                cb_rect.center(),
                Align2::CENTER_CENTER,
                "✓",
                FontId::proportional(12.5),
                theme::ACCENT_CONTAINER,
            );
        } else {
            painter.circle_stroke(
                cb_rect.center(),
                10.5,
                Stroke::new(1.5, Color32::from_rgba_unmultiplied(255, 255, 255, 210)),
            );
        }
    }

    // Hover bottom rounded filename scrim.
    if hovered && settings.show_filenames_on_hover && draw_rect.width() >= 112.0 {
        let bar_bg = Rect::from_min_max(
            Pos2::new(draw_rect.left(), draw_rect.bottom() - 28.0),
            draw_rect.max,
        );
        painter.rect_filled(
            bar_bg,
            CornerRadius {
                nw: 0,
                ne: 0,
                sw: draw_radius.sw,
                se: draw_radius.se,
            },
            Color32::from_rgba_unmultiplied(10, 11, 14, 165),
        );
        let cap_right = if item.media_type == MediaType::Video && item.duration_ms > 0 {
            draw_rect.right() - 50.0
        } else {
            draw_rect.right() - 8.0
        };
        let cap_w = cap_right - (draw_rect.left() + 30.0);
        if cap_w > 24.0 {
            let max_c = (cap_w / 6.3).max(6.0) as usize;
            painter.text(
                Pos2::new(draw_rect.left() + 30.0, draw_rect.bottom() - 14.0),
                Align2::LEFT_CENTER,
                truncate_right(&item.file_name, max_c),
                FontId::proportional(11.0),
                Color32::WHITE,
            );
        }
    }

    // Bottom-left crisp vector heart button.
    let heart_rect = Rect::from_min_size(
        Pos2::new(draw_rect.left() + 7.0, draw_rect.bottom() - 24.0),
        Vec2::new(20.0, 20.0),
    );
    let heart_hovered = pointer_pos.is_some_and(|p| heart_rect.expand(4.0).contains(p));
    if item.is_favorite || hovered {
        if !item.is_favorite {
            painter.circle_filled(
                heart_rect.center(),
                10.0,
                Color32::from_rgba_unmultiplied(12, 13, 16, 150),
            );
        }
        theme::draw_icon(
            painter,
            if item.is_favorite { Icon::HeartFilled } else { Icon::Heart },
            heart_rect.center(),
            13.0,
            if item.is_favorite {
                theme::FAVORITE_RED
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 215)
            },
        );
    }

    // Subtle M3 hover ring.
    if hovered && !is_selected {
        painter.rect_stroke(
            draw_rect,
            draw_radius,
            Stroke::new(1.8, theme::ACCENT),
            StrokeKind::Inside,
        );
    }

    if resp.clicked() {
        let mods = ui.input(|i| i.modifiers);
        let click_pos = ui.input(|i| i.pointer.interact_pos());
        if heart_hovered && click_pos.is_some_and(|p| heart_rect.expand(4.0).contains(p)) {
            actions.push(GridAction::ToggleFavorite { id: item.id });
        } else if (cb_hovered && click_pos.is_some_and(|p| cb_rect.expand(4.0).contains(p)))
            || mods.ctrl
            || mods.command
            || mods.shift
            || selection_active
        {
            actions.push(GridAction::SelectItem {
                id: item.id,
                toggle: mods.ctrl || mods.command || cb_hovered || selection_active,
                range: mods.shift,
            });
        } else {
            actions.push(GridAction::OpenViewer { item_idx });
        }
    }

    resp.context_menu(|ui| {
        if ui.button("Open Full Screen").clicked() {
            actions.push(GridAction::OpenViewer { item_idx });
            ui.close();
        }
        if ui
            .button(if item.is_favorite {
                "Remove from Favorites"
            } else {
                "Add to Favorites"
            })
            .clicked()
        {
            actions.push(GridAction::ToggleFavorite { id: item.id });
            ui.close();
        }
        ui.separator();
        if ui.button("Show in File Explorer").clicked() {
            actions.push(GridAction::OpenInExplorer {
                path: item.path.clone(),
            });
            ui.close();
        }
        if ui.button("Copy File Path").clicked() {
            actions.push(GridAction::CopyPath {
                path: item.path.clone(),
            });
            ui.close();
        }
        if item.media_type == MediaType::Image && ui.button("Copy Image").clicked() {
            actions.push(GridAction::CopyImage {
                path: item.path.clone(),
                ext: item.ext.to_string(),
            });
            ui.close();
        }
        ui.separator();
        if ui
            .button(egui::RichText::new("Move to Recycle Bin").color(theme::DANGER_RED))
            .clicked()
        {
            actions.push(GridAction::DeleteItem {
                id: item.id,
                path: item.path.clone(),
            });
            ui.close();
        }
    });
}

/// Draw texture center-cropped (cover) with true GPU-accelerated rounded corners.
pub fn draw_image_cover_rounded(
    ui: &egui::Ui,
    rect: Rect,
    tex: &egui::TextureHandle,
    corner_radius: CornerRadius,
) {
    let [tw, th] = tex.resolution();
    if tw == 0 || th == 0 {
        return;
    }
    let tex_aspect = tw as f32 / th as f32;
    let rect_aspect = rect.width() / rect.height().max(1.0);

    let uv = if tex_aspect > rect_aspect {
        let frac = rect_aspect / tex_aspect;
        let pad = (1.0 - frac) * 0.5;
        Rect::from_min_max(Pos2::new(pad, 0.0), Pos2::new(1.0 - pad, 1.0))
    } else {
        let frac = tex_aspect / rect_aspect;
        let pad = (1.0 - frac) * 0.5;
        Rect::from_min_max(Pos2::new(0.0, pad), Pos2::new(1.0, 1.0 - pad))
    };

    egui::Image::from_texture((tex.id(), rect.size()))
        .uv(uv)
        .corner_radius(corner_radius)
        .paint_at(ui, rect);
}

/// Draw texture preserving aspect ratio (contain/fit) with rounded corners.
pub fn draw_image_contain_rounded(
    ui: &egui::Ui,
    rect: Rect,
    tex: &egui::TextureHandle,
    corner_radius: CornerRadius,
) {
    let [tw, th] = tex.resolution();
    if tw == 0 || th == 0 {
        return;
    }
    let tex_aspect = tw as f32 / th as f32;
    let rect_aspect = rect.width() / rect.height().max(1.0);
    let (dw, dh) = if tex_aspect > rect_aspect {
        (rect.width(), rect.width() / tex_aspect)
    } else {
        (rect.height() * tex_aspect, rect.height())
    };
    let dst = Rect::from_center_size(rect.center(), Vec2::new(dw, dh));
    egui::Image::from_texture((tex.id(), dst.size()))
        .corner_radius(corner_radius)
        .paint_at(ui, dst);
}

fn truncate_right(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars <= 3 {
        return "...".to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

fn truncate_left(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars <= 3 {
        return "...".to_string();
    }
    let skip = count.saturating_sub(max_chars - 1);
    let mut out = String::from("…");
    out.extend(s.chars().skip(skip));
    out
}
