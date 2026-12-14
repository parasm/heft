//! The window: a size-sorted folder tree on the left, a treemap of the same data on the right,
//! and a bar at the bottom with the selected item's path and a button to open it in Explorer.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Align2, Color32, FontId, Key, Layout, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};

use crate::fmt;
use crate::kind::Kind;
use crate::platform::{self, Drive};
use crate::scan::{self, Progress};
use crate::tree::{ROOT, Tree};
use crate::treemap::{self, Tile, TileKind};

// Dark chart chrome. The three kind colours are the first three slots of a palette checked for
// every-pair separation under colour-blindness; don't add a fourth hue without re-checking.
const SURFACE: Color32 = Color32::from_rgb(0x19, 0x19, 0x19);
const PLANE: Color32 = Color32::from_rgb(0x0b, 0x0b, 0x0b);
const INK: Color32 = Color32::from_rgb(0xef, 0xef, 0xef);
const INK2: Color32 = Color32::from_rgb(0x9c, 0x9c, 0x9c);
const HAIRLINE: Color32 = Color32::from_rgb(0x30, 0x30, 0x30);
const ROW_HOVER: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
const ROW_SELECTED: Color32 = Color32::from_rgb(0x34, 0x3a, 0x42);
const GROUP_ODD: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
const GROUP_EVEN: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x2e);
const REST: Color32 = Color32::from_rgb(0x3c, 0x3c, 0x3c);
const NEUTRAL: Color32 = Color32::from_rgb(0x62, 0x62, 0x62);
const NEUTRAL_MARK: Color32 = Color32::from_rgb(0x8c, 0x8c, 0x8c);

const ROW_H: f32 = 24.0;
const COL_SIZE: f32 = 82.0;
const COL_SHARE: f32 = 128.0;
const COL_FILES: f32 = 84.0;

fn kind_colour(kind: Kind) -> Color32 {
    match kind {
        Kind::Games => Color32::from_rgb(0x33, 0x8c, 0xed),
        Kind::Models => Color32::from_rgb(0xe7, 0x66, 0x24),
        Kind::Media => Color32::from_rgb(0x00, 0xa8, 0x88),
        Kind::Other => NEUTRAL,
    }
}

/// The colour of the small mark beside a name; neutral items get a lighter grey than map tiles
/// so the mark still reads on a row background.
fn mark_colour(kind: Kind) -> Color32 {
    if kind == Kind::Other { NEUTRAL_MARK } else { kind_colour(kind) }
}

fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Options used only for testing the window from the command line.
#[derive(Default)]
pub struct Dev {
    /// Start scanning this folder straight away.
    pub scan: Option<PathBuf>,
    /// Save a picture of the window to this PNG once it has something to show, then close.
    pub snapshot: Option<PathBuf>,
    /// Open on the "Largest files" tab.
    pub largest_tab: bool,
    /// Select the largest file once the scan finishes.
    pub select: bool,
    /// Take the snapshot while the scan is still running, to see the progress screen.
    pub during: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Folders,
    Largest,
}

enum Action {
    /// Select without moving the list.
    Select(u32),
    Toggle(u32),
    /// Select, open the folders above it and scroll the tree to it.
    Reveal(u32),
    /// Show this folder in the map.
    Zoom(u32),
    Open(u32),
    Copy(u32),
}

struct Job {
    root: String,
    progress: Arc<Progress>,
    rx: Receiver<Option<Tree>>,
    started: Instant,
    /// Bytes Windows says are in use, when a whole drive is being scanned.
    expected: Option<u64>,
}

struct App {
    drives: Vec<Drive>,
    job: Option<Job>,
    tree: Option<Tree>,
    /// What Windows reported as used for the scanned drive, if a whole drive was scanned.
    drive_used: Option<u64>,
    problem: Option<String>,

    tab: Tab,
    expanded: HashSet<u32>,
    rows: Vec<(u32, u16)>,
    rows_dirty: bool,
    selected: Option<u32>,
    reveal: Option<u32>,
    scroll_to_row: Option<usize>,
    /// Scroll offset and height of the tree list last frame.
    list_view: (f32, f32),

    /// The folder the map is showing.
    focus: u32,
    tiles: Vec<Tile>,
    tiles_key: Option<(u32, [i32; 4])>,
    menu_node: Option<u32>,

    notice: Option<(String, Instant)>,
    icon: Option<egui::TextureHandle>,
    dev: Dev,
    frames: u32,
    ready_frames: u32,
}

pub fn run(dev: Dev) -> Result<(), String> {
    let icon = egui::IconData { rgba: crate::icon::rgba(128), width: 128, height: 128 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Heft").with_inner_size([1320.0, 820.0]).with_min_inner_size([940.0, 560.0]).with_icon(Arc::new(icon)).with_drag_and_drop(true),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "Heft",
        options,
        Box::new(move |cc| {
            setup_style(&cc.egui_ctx);
            Ok(Box::new(App::new(dev)))
        }),
    )
    .map_err(|e| e.to_string())
}

fn setup_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    // The system UI font reads better than the built-in one and covers more file names.
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("segoe".into(), Arc::new(egui::FontData::from_owned(bytes)));
        if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            family.insert(0, "segoe".into());
        }
        ctx.set_fonts(fonts);
    }
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(10.0, 5.0);
        style.spacing.interact_size.y = 26.0;
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
        let v = &mut style.visuals;
        v.panel_fill = SURFACE;
        v.window_fill = Color32::from_rgb(0x22, 0x22, 0x22);
        v.extreme_bg_color = PLANE;
        v.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(0xd6, 0xd6, 0xd6);
        v.widgets.noninteractive.bg_stroke.color = HAIRLINE;
        v.widgets.inactive.fg_stroke.color = INK;
        v.selection.bg_fill = ROW_SELECTED;
        v.selection.stroke.color = INK;
    });
}

impl App {
    fn new(dev: Dev) -> Self {
        App {
            drives: platform::drives(),
            job: None,
            tree: None,
            drive_used: None,
            problem: None,
            tab: if dev.largest_tab { Tab::Largest } else { Tab::Folders },
            expanded: HashSet::new(),
            rows: Vec::new(),
            rows_dirty: true,
            selected: None,
            reveal: None,
            scroll_to_row: None,
            list_view: (0.0, 0.0),
            focus: ROOT,
            tiles: Vec::new(),
            tiles_key: None,
            menu_node: None,
            notice: None,
            icon: None,
            dev,
            frames: 0,
            ready_frames: 0,
        }
    }

    fn start_scan(&mut self, ctx: &egui::Context, path: &Path) {
        if let Some(job) = &self.job {
            job.progress.cancel.store(true, Relaxed);
        }
        self.drives = platform::drives();
        let root = scan::display_root(path);
        let progress = Arc::new(Progress::default());
        let (tx, rx) = channel();
        let expected = platform::drive_for_root(&self.drives, &root).map(Drive::used);
        {
            let (root, progress, ctx) = (root.clone(), progress.clone(), ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(scan::scan(Path::new(&root), &progress));
                ctx.request_repaint();
            });
        }
        self.job = Some(Job { root, progress, rx, started: Instant::now(), expected });
        self.tree = None;
        self.problem = None;
        self.selected = None;
        self.tiles.clear();
        self.tiles_key = None;
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let result = match &self.job {
            Some(job) => job.rx.try_recv(),
            None => return,
        };
        match result {
            Ok(Some(tree)) => {
                self.drive_used = self.job.take().and_then(|job| job.expected);
                self.expanded = HashSet::from([ROOT]);
                self.rows_dirty = true;
                self.focus = ROOT;
                self.selected = None;
                self.reveal = None;
                self.tiles_key = None;
                self.ready_frames = 0;
                if self.dev.select
                    && let Some(&largest) = tree.largest.first()
                {
                    self.apply(ctx, &tree, Action::Reveal(largest));
                    self.tab = if self.dev.largest_tab { Tab::Largest } else { Tab::Folders };
                }
                self.tree = Some(tree);
            }
            Ok(None) => self.job = None,
            Err(TryRecvError::Disconnected) => {
                let root = self.job.take().map(|job| job.root).unwrap_or_default();
                self.problem = Some(format!("The scan of {root} stopped unexpectedly."));
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
        }
    }

    fn select(&mut self, tree: &Tree, node: u32) {
        self.selected = Some(node);
        // Keep the selection on the map: step back out if it lies outside the folder shown.
        if !tree.is_within(node, self.focus) {
            self.focus = ROOT;
        }
    }

    fn apply(&mut self, ctx: &egui::Context, tree: &Tree, action: Action) {
        match action {
            Action::Select(node) => self.select(tree, node),
            Action::Toggle(node) => {
                if !self.expanded.remove(&node) {
                    self.expanded.insert(node);
                }
                self.rows_dirty = true;
            }
            Action::Reveal(node) => {
                self.select(tree, node);
                let mut at = node;
                while let Some(parent) = tree.parent(at) {
                    self.expanded.insert(parent);
                    at = parent;
                }
                self.rows_dirty = true;
                self.tab = Tab::Folders;
                self.reveal = Some(node);
            }
            Action::Zoom(node) => {
                if tree.is_dir(node) {
                    self.focus = node;
                }
            }
            Action::Open(node) => platform::open_in_explorer(&tree.path(node), tree.is_dir(node)),
            Action::Copy(node) => {
                ctx.copy_text(tree.path(node));
                self.notice = Some(("Path copied".into(), Instant::now()));
            }
        }
    }

    fn rebuild_rows(&mut self, tree: &Tree) {
        self.rows.clear();
        let mut stack = vec![(ROOT, 0u16)];
        while let Some((node, depth)) = stack.pop() {
            self.rows.push((node, depth));
            if tree.is_dir(node) && self.expanded.contains(&node) {
                stack.extend(tree.children(node).rev().map(|child| (child, depth + 1)));
            }
        }
        self.rows_dirty = false;
    }

    /// Arrow keys walk the tree; Enter opens the selection in Explorer; Backspace zooms the map out.
    fn keyboard(&mut self, ui: &egui::Ui, tree: &Tree, actions: &mut Vec<Action>) {
        let pressed = |key| ui.input(|i| i.key_pressed(key));
        if pressed(Key::Backspace)
            && let Some(parent) = tree.parent(self.focus)
        {
            actions.push(Action::Zoom(parent));
        }
        let Some(selected) = self.selected else { return };
        if pressed(Key::Enter) {
            actions.push(Action::Open(selected));
        }
        if self.tab != Tab::Folders {
            return;
        }
        let (down, up, right, left) = (pressed(Key::ArrowDown), pressed(Key::ArrowUp), pressed(Key::ArrowRight), pressed(Key::ArrowLeft));
        if !(down || up || right || left) {
            return;
        }
        let Some(index) = self.rows.iter().position(|(node, _)| *node == selected) else { return };
        let open = tree.is_dir(selected) && self.expanded.contains(&selected);
        let target = if down || (right && open) {
            self.rows.get(index + 1).map(|r| r.0)
        } else if up {
            index.checked_sub(1).map(|i| self.rows[i].0)
        } else if right {
            if tree.is_dir(selected) {
                actions.push(Action::Toggle(selected));
            }
            None
        } else if open {
            actions.push(Action::Toggle(selected));
            None
        } else {
            tree.parent(selected)
        };
        if let Some(target) = target {
            actions.push(Action::Reveal(target));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Small drawing helpers
// ---------------------------------------------------------------------------------------------

/// One line of text, cut with an ellipsis if it would run past `max_width`.
fn elided(painter: &egui::Painter, text: &str, font: FontId, colour: Color32, max_width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, colour);
    job.wrap = egui::text::TextWrapping { max_width: max_width.max(0.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    painter.layout_job(job)
}

fn folder_mark(painter: &egui::Painter, centre: egui::Pos2, colour: Color32) {
    painter.rect_filled(Rect::from_min_size(centre + vec2(-7.0, -6.0), vec2(6.0, 3.0)), 1.0, colour);
    painter.rect_filled(Rect::from_min_size(centre + vec2(-7.0, -4.0), vec2(14.0, 10.0)), 2.0, colour);
}

fn file_mark(painter: &egui::Painter, centre: egui::Pos2, colour: Color32) {
    painter.rect_filled(Rect::from_center_size(centre, vec2(8.0, 10.0)), 1.5, colour);
}

fn arrow(painter: &egui::Painter, centre: egui::Pos2, open: bool) {
    let points = if open {
        vec![centre + vec2(-4.5, -2.5), centre + vec2(4.5, -2.5), centre + vec2(0.0, 3.5)]
    } else {
        vec![centre + vec2(-2.5, -4.5), centre + vec2(3.5, 0.0), centre + vec2(-2.5, 4.5)]
    };
    painter.add(egui::Shape::convex_polygon(points, INK2, Stroke::NONE));
}

fn row_background(painter: &egui::Painter, rect: Rect, selected: bool, hovered: bool) {
    if selected {
        painter.rect_filled(rect, 3.0, ROW_SELECTED);
    } else if hovered {
        painter.rect_filled(rect, 3.0, ROW_HOVER);
    }
}

fn item_menu(ui: &mut egui::Ui, tree: &Tree, node: u32, actions: &mut Vec<Action>) {
    if ui.button("Open in Explorer").clicked() {
        actions.push(Action::Open(node));
        ui.close();
    }
    if ui.button("Copy path").clicked() {
        actions.push(Action::Copy(node));
        ui.close();
    }
    if tree.is_dir(node) && ui.button("Show this folder in the map").clicked() {
        actions.push(Action::Zoom(node));
        ui.close();
    }
}

fn to_egui(r: treemap::Rect) -> Rect {
    // Whole pixels keep edges crisp; one pixel off the right and bottom is the gap between tiles.
    let (x0, y0, x1, y1) = (r.x.round(), r.y.round(), (r.x + r.w).round(), (r.y + r.h).round());
    Rect::from_min_max(pos2(x0, y0), pos2((x1 - 1.0).max(x0), (y1 - 1.0).max(y0)))
}

// ---------------------------------------------------------------------------------------------
// Panels
// ---------------------------------------------------------------------------------------------

impl App {
    fn top_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut scan: Option<PathBuf> = None;
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if let Some(icon) = &self.icon {
                ui.add(egui::Image::from_texture((icon.id(), vec2(22.0, 22.0))));
            }
            ui.label(RichText::new("Heft").size(17.0).strong().color(INK));
            ui.add_space(10.0);
            // The start screen has its own, larger drive buttons.
            let drives: &[Drive] = if self.tree.is_some() || self.job.is_some() { &self.drives } else { &[] };
            for drive in drives {
                let label = format!("{}  {} free of {}", drive.root.trim_end_matches('\\'), fmt::bytes(drive.free), fmt::bytes(drive.total));
                let hint = if drive.label.is_empty() { format!("Scan {}", drive.root) } else { format!("Scan {} ({})", drive.root, drive.label) };
                if ui.button(label).on_hover_text(hint).clicked() {
                    scan = Some(PathBuf::from(&drive.root));
                }
            }
            if ui.button("Choose folder…").clicked()
                && let Some(dir) = rfd::FileDialog::new().set_title("Folder to measure").pick_folder()
            {
                scan = Some(dir);
            }
            if let Some(tree) = &self.tree
                && ui.button("Rescan").on_hover_text("Measure the same place again").clicked()
            {
                scan = Some(PathBuf::from(tree.name(ROOT)));
            }
        });
        if let Some(tree) = &self.tree {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.label(RichText::new(tree.name(ROOT)).strong().color(INK));
                ui.label(format!(
                    "  ·  {} in {} files and {} folders  ·  measured in {:.1} s",
                    fmt::bytes(tree.size(ROOT)),
                    fmt::count(u64::from(tree.node(ROOT).files)),
                    fmt::count(tree.folders),
                    tree.elapsed.as_secs_f64()
                ));
                if tree.unreadable > 0 {
                    let what = if tree.unreadable == 1 { "1 folder".to_owned() } else { format!("{} folders", fmt::count(u64::from(tree.unreadable))) };
                    ui.label(format!("  ·  {what} could not be opened"))
                        .on_hover_text("Windows keeps some folders (other accounts, parts of C:\\Windows, System Volume Information) closed to ordinary programs. Start Heft as administrator to include them.");
                }
                if let Some(used) = self.drive_used
                    && used > tree.size(ROOT)
                    && (used - tree.size(ROOT)) * 100 > used
                {
                    ui.label(format!("  ·  {} more is in use but not visible", fmt::bytes(used - tree.size(ROOT)))).on_hover_text(format!(
                        "Windows reports {} used on this drive. The difference is in folders Heft could not open, restore points, and the file system's own bookkeeping.",
                        fmt::bytes(used)
                    ));
                }
            });
        }
        ui.add_space(4.0);
        if let Some(path) = scan {
            self.start_scan(ctx, &path);
        }
    }

    fn start_screen(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut scan: Option<PathBuf> = None;
        ui.add_space((ui.available_height() * 0.16).max(12.0));
        ui.vertical_centered(|ui| {
            if let Some(icon) = &self.icon {
                ui.add(egui::Image::from_texture((icon.id(), vec2(64.0, 64.0))));
            }
            ui.add_space(6.0);
            ui.label(RichText::new("What is filling your disk?").size(22.0).strong().color(INK));
            ui.label(RichText::new("Pick a drive, or drop a folder here. Heft only reads sizes; it never changes or deletes anything.").color(INK2));
            if let Some(problem) = &self.problem {
                ui.colored_label(ui.visuals().error_fg_color, problem);
            }
            ui.add_space(14.0);
            for drive in &self.drives {
                let (rect, resp) = ui.allocate_exact_size(vec2(460.0, 62.0), Sense::click());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 8.0, if resp.hovered() { GROUP_EVEN } else { GROUP_ODD });
                painter.rect_stroke(rect, 8.0, Stroke::new(1.0, HAIRLINE), StrokeKind::Inside);
                let title = if drive.label.is_empty() { drive.root.clone() } else { format!("{}  {}", drive.root, drive.label) };
                painter.text(rect.min + vec2(14.0, 10.0), Align2::LEFT_TOP, title, font(15.0), INK);
                painter.text(pos2(rect.max.x - 14.0, rect.min.y + 11.0), Align2::RIGHT_TOP, format!("{} used of {}", fmt::bytes(drive.used()), fmt::bytes(drive.total)), font(13.0), INK2);
                let track = Rect::from_min_max(pos2(rect.min.x + 14.0, rect.max.y - 20.0), pos2(rect.max.x - 14.0, rect.max.y - 14.0));
                painter.rect_filled(track, 3.0, HAIRLINE);
                let mut fill = track;
                fill.max.x = track.min.x + track.width() * (drive.used() as f32 / drive.total.max(1) as f32).clamp(0.0, 1.0);
                painter.rect_filled(fill, 3.0, NEUTRAL_MARK);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    scan = Some(PathBuf::from(&drive.root));
                }
                ui.add_space(2.0);
            }
            ui.add_space(8.0);
            if ui.button("Choose a folder…").clicked()
                && let Some(dir) = rfd::FileDialog::new().set_title("Folder to measure").pick_folder()
            {
                scan = Some(dir);
            }
        });
        if let Some(path) = scan {
            self.start_scan(ctx, &path);
        }
    }

    fn scanning_screen(&mut self, ui: &mut egui::Ui) {
        let Some(job) = &self.job else { return };
        let (files, dirs, bytes) = (job.progress.files.load(Relaxed), job.progress.dirs.load(Relaxed), job.progress.bytes.load(Relaxed));
        ui.add_space((ui.available_height() * 0.24).max(12.0));
        ui.vertical_centered(|ui| {
            ui.horizontal(|ui| {
                // Centre the spinner and title as one unit.
                let title = format!("Measuring {}", job.root);
                let width = ui.painter().layout_no_wrap(title.clone(), font(20.0), INK).size().x + 34.0;
                ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
                ui.spinner();
                ui.label(RichText::new(title).size(20.0).strong().color(INK));
            });
            ui.add_space(10.0);
            ui.label(RichText::new(fmt::bytes(bytes)).size(40.0).color(INK));
            ui.label(format!("{} files in {} folders  ·  {:.0} s", fmt::count(files), fmt::count(dirs), job.started.elapsed().as_secs_f64()));
            ui.add_space(8.0);
            if let Some(expected) = job.expected.filter(|e| *e > 0) {
                let fraction = (bytes as f32 / expected as f32).clamp(0.0, 1.0);
                ui.add(egui::ProgressBar::new(fraction).desired_width(460.0).desired_height(8.0).fill(NEUTRAL_MARK));
                ui.label(RichText::new(format!("{} of the {} in use", fmt::percent(bytes.min(expected), expected), fmt::bytes(expected))).color(INK2));
            }
            ui.add_space(4.0);
            let current = job.progress.current();
            let galley = elided(ui.painter(), &current, font(12.5), INK2, 640.0);
            let (rect, _) = ui.allocate_exact_size(vec2(640.0, 18.0), Sense::hover());
            ui.painter().galley(pos2(rect.center().x - galley.size().x / 2.0, rect.min.y), galley, INK2);
            ui.add_space(10.0);
            if ui.button("Stop").clicked() {
                job.progress.cancel.store(true, Relaxed);
            }
        });
    }

    fn selection_bar(&mut self, ui: &mut egui::Ui, tree: &Tree, actions: &mut Vec<Action>) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let Some(node) = self.selected else {
                ui.label(RichText::new("Click a folder, a file or a block on the map to see its path here.").color(INK2));
                ui.add_space(ui.available_width());
                return;
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Copy path").clicked() {
                    actions.push(Action::Copy(node));
                }
                let label = if tree.is_dir(node) { "Open in Explorer" } else { "Show in Explorer" };
                if ui.button(RichText::new(label).strong()).on_hover_text("Enter").clicked() {
                    actions.push(Action::Open(node));
                }
                if let Some((text, at)) = &self.notice
                    && at.elapsed() < Duration::from_secs(2)
                {
                    ui.label(RichText::new(text).color(INK2));
                    ui.ctx().request_repaint_after(Duration::from_millis(300));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                    let colour = mark_colour(tree.kind(node));
                    if tree.is_dir(node) {
                        folder_mark(ui.painter(), rect.center(), colour);
                    } else {
                        file_mark(ui.painter(), rect.center(), colour);
                    }
                    ui.label(RichText::new(fmt::bytes(tree.size(node))).strong().color(INK));
                    ui.add(egui::Label::new(RichText::new(tree.path(node)).monospace().color(INK)).truncate().selectable(true));
                });
            });
        });
        ui.add_space(6.0);
    }

    fn list_pane(&mut self, ui: &mut egui::Ui, tree: &Tree, actions: &mut Vec<Action>) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Folders, "Folders");
            ui.selectable_value(&mut self.tab, Tab::Largest, format!("Largest files ({})", tree.largest.len()));
        });
        ui.add_space(2.0);
        match self.tab {
            Tab::Folders => self.folders(ui, tree, actions),
            Tab::Largest => self.largest(ui, tree, actions),
        }
    }

    fn column_header(ui: &mut egui::Ui, columns: &[(&str, f32)], first: &str) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.text(pos2(rect.min.x + 8.0, rect.center().y), Align2::LEFT_CENTER, first, font(12.0), INK2);
        let mut right = rect.max.x - 14.0;
        for (title, width) in columns.iter().rev() {
            painter.text(pos2(right, rect.center().y), Align2::RIGHT_CENTER, *title, font(12.0), INK2);
            right -= width;
        }
        painter.hline(rect.x_range(), rect.max.y, Stroke::new(1.0, HAIRLINE));
    }

    fn folders(&mut self, ui: &mut egui::Ui, tree: &Tree, actions: &mut Vec<Action>) {
        if self.rows_dirty {
            self.rebuild_rows(tree);
        }
        if let Some(node) = self.reveal.take() {
            self.scroll_to_row = self.rows.iter().position(|(n, _)| *n == node);
        }
        Self::column_header(ui, &[("Size", COL_SIZE), ("Share of parent", COL_SHARE), ("Files", COL_FILES)], "Name");

        let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("folders");
        if let Some(index) = self.scroll_to_row.take() {
            let y = index as f32 * ROW_H;
            let (offset, height) = self.list_view;
            // Before the list has been shown once its height is unknown; the space left is close enough.
            let height = if height > 0.0 { height } else { ui.available_height() };
            if y < offset || y + ROW_H > offset + height {
                area = area.vertical_scroll_offset((y - height / 2.0 + ROW_H / 2.0).max(0.0));
            }
        }
        let selected = self.selected;
        let (rows, expanded) = (&self.rows, &self.expanded);
        let output = ui
            .scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                area.show_rows(ui, ROW_H, rows.len(), |ui, range| {
                    for &(node, depth) in &rows[range] {
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                        let painter = ui.painter_at(rect);
                        let is_dir = tree.is_dir(node);
                        row_background(&painter, rect, selected == Some(node), resp.hovered());

                        let mid = rect.center().y;
                        let indent = rect.min.x + 6.0 + f32::from(depth.min(40)) * 16.0;
                        let has_children = is_dir && !tree.children(node).is_empty();
                        if has_children {
                            arrow(&painter, pos2(indent + 7.0, mid), expanded.contains(&node));
                        }
                        let colour = mark_colour(tree.kind(node));
                        if is_dir {
                            folder_mark(&painter, pos2(indent + 25.0, mid), colour);
                        } else {
                            file_mark(&painter, pos2(indent + 25.0, mid), colour);
                        }

                        // Right-hand columns, laid out from the right edge.
                        let right = rect.max.x - 14.0;
                        if is_dir {
                            painter.text(pos2(right, mid), Align2::RIGHT_CENTER, fmt::count(u64::from(tree.node(node).files)), font(12.5), INK2);
                        }
                        let share_right = right - COL_FILES;
                        let whole = tree.parent(node).map_or(tree.size(node), |p| tree.size(p));
                        painter.text(pos2(share_right, mid), Align2::RIGHT_CENTER, fmt::percent(tree.size(node), whole), font(12.5), INK2);
                        let track = Rect::from_min_max(pos2(share_right - COL_SHARE + 12.0, mid - 3.0), pos2(share_right - 50.0, mid + 3.0));
                        painter.rect_filled(track, 3.0, HAIRLINE);
                        if whole > 0 && tree.size(node) > 0 {
                            let mut fill = track;
                            fill.max.x = track.min.x + (track.width() * (tree.size(node) as f32 / whole as f32)).max(2.0);
                            painter.rect_filled(fill, 3.0, colour);
                        }
                        let size_right = share_right - COL_SHARE;
                        painter.text(pos2(size_right, mid), Align2::RIGHT_CENTER, fmt::bytes(tree.size(node)), font(13.5), INK);

                        let name_left = indent + 38.0;
                        let name_width = size_right - COL_SIZE + 6.0 - name_left;
                        let note = if tree.is_unreadable(node) {
                            Some("no access")
                        } else if tree.is_link(node) {
                            Some("hard link, counted where it first appears")
                        } else {
                            None
                        };
                        let name = note.map_or_else(|| tree.name(node).to_owned(), |note| format!("{}   ({note})", tree.name(node)));
                        let galley = elided(&painter, &name, font(13.5), if note.is_some() { INK2 } else { INK }, name_width);
                        let cut_short = galley.elided;
                        painter.galley(pos2(name_left, mid - galley.size().y / 2.0), galley, INK);

                        let on_arrow = has_children && resp.interact_pointer_pos().is_some_and(|p| p.x < indent + 16.0);
                        if resp.clicked() {
                            actions.push(Action::Select(node));
                            if on_arrow {
                                actions.push(Action::Toggle(node));
                            }
                        }
                        if resp.double_clicked() && has_children && !on_arrow {
                            actions.push(Action::Toggle(node));
                        }
                        // A name that didn't fit is shown in full on hover.
                        let resp = if cut_short { resp.on_hover_text(name) } else { resp };
                        resp.context_menu(|ui| item_menu(ui, tree, node, actions));
                    }
                })
            })
            .inner;
        self.list_view = (output.state.clamped_offset().y, output.inner_rect.height());
    }

    fn largest(&mut self, ui: &mut egui::Ui, tree: &Tree, actions: &mut Vec<Action>) {
        Self::column_header(ui, &[("Size", COL_SIZE)], "File and folder");
        let selected = self.selected;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("largest").show_rows(ui, ROW_H, tree.largest.len(), |ui, range| {
                for index in range {
                    let node = tree.largest[index];
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                    let painter = ui.painter_at(rect);
                    row_background(&painter, rect, selected == Some(node), resp.hovered());
                    let mid = rect.center().y;
                    painter.text(pos2(rect.min.x + 34.0, mid), Align2::RIGHT_CENTER, (index + 1).to_string(), font(12.0), INK2);
                    file_mark(&painter, pos2(rect.min.x + 48.0, mid), mark_colour(tree.kind(node)));
                    let right = rect.max.x - 14.0;
                    painter.text(pos2(right, mid), Align2::RIGHT_CENTER, fmt::bytes(tree.size(node)), font(13.5), INK);

                    let left = rect.min.x + 60.0;
                    let width = right - COL_SIZE - left;
                    let name = elided(&painter, tree.name(node), font(13.5), INK, width * 0.5);
                    let name_width = name.size().x;
                    painter.galley(pos2(left, mid - name.size().y / 2.0), name, INK);
                    if let Some(parent) = tree.parent(node) {
                        let folder = elided(&painter, &tree.path(parent), font(12.5), INK2, width - name_width - 14.0);
                        painter.galley(pos2(left + name_width + 12.0, mid - folder.size().y / 2.0), folder, INK2);
                    }

                    if resp.clicked() {
                        actions.push(Action::Select(node));
                    }
                    if resp.double_clicked() {
                        actions.push(Action::Reveal(node));
                    }
                    resp.on_hover_text("Double-click to find it in the folder tree").context_menu(|ui| item_menu(ui, tree, node, actions));
                }
            });
        });
    }

    fn map_pane(&mut self, ui: &mut egui::Ui, tree: &Tree, actions: &mut Vec<Action>) {
        // Legend: what each colour means and how much of this scan it covers.
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            for kind in [Kind::Games, Kind::Models, Kind::Media, Kind::Other] {
                let (rect, _) = ui.allocate_exact_size(vec2(12.0, 16.0), Sense::hover());
                ui.painter().rect_filled(Rect::from_center_size(rect.center(), vec2(12.0, 12.0)), 3.0, kind_colour(kind));
                ui.label(RichText::new(kind.label()).color(INK));
                ui.label(RichText::new(fmt::bytes(tree.kind_totals[kind as usize])).color(INK2));
                ui.add_space(10.0);
            }
        });

        // Where the map is looking, as clickable steps back up.
        ui.horizontal(|ui| {
            let chain = tree.chain(self.focus);
            let hidden = if chain.len() > 5 { 1..chain.len() - 3 } else { 0..0 };
            for (i, &node) in chain.iter().enumerate() {
                if hidden.contains(&i) {
                    if i == hidden.start {
                        ui.label(RichText::new("…  ›").color(INK2));
                    }
                    continue;
                }
                let here = node == self.focus;
                let text = RichText::new(tree.name(node)).color(if here { INK } else { INK2 });
                if ui.add(egui::Button::new(if here { text.strong() } else { text }).frame(false)).clicked() && !here {
                    actions.push(Action::Zoom(node));
                }
                if !here {
                    ui.label(RichText::new("›").color(INK2));
                }
            }
            ui.label(RichText::new(fmt::bytes(tree.size(self.focus))).color(INK2));
        });

        let available = ui.available_rect_before_wrap();
        let map_rect = Rect::from_min_max(available.min, pos2(available.max.x, available.max.y - 24.0));
        if map_rect.width() < 20.0 || map_rect.height() < 20.0 {
            return;
        }
        let resp = ui.allocate_rect(map_rect, Sense::click());
        let key = (self.focus, [map_rect.min.x, map_rect.min.y, map_rect.width(), map_rect.height()].map(|v| v.round() as i32));
        if self.tiles_key != Some(key) {
            self.tiles = treemap::layout(tree, self.focus, treemap::Rect { x: map_rect.min.x, y: map_rect.min.y, w: map_rect.width(), h: map_rect.height() });
            self.tiles_key = Some(key);
        }

        let painter = ui.painter_at(map_rect);
        painter.rect_filled(map_rect, 0.0, PLANE);
        if self.tiles.is_empty() {
            painter.text(map_rect.center(), Align2::CENTER_CENTER, "This folder is empty.", font(14.0), INK2);
        }
        for tile in &self.tiles {
            let r = to_egui(tile.rect);
            match tile.kind {
                TileKind::Group if tile.depth == 0 => {}
                TileKind::Group => {
                    painter.rect_filled(r, 3.0, if tile.depth % 2 == 1 { GROUP_ODD } else { GROUP_EVEN });
                    if tile.header > 0.0 {
                        let size = painter.layout_no_wrap(fmt::bytes(tree.size(tile.node)), font(11.5), INK2);
                        // A folded run of single-child folders is titled with all of them.
                        let mut title = tree.name(tile.last).to_owned();
                        let mut at = tile.last;
                        while at != tile.node
                            && let Some(parent) = tree.parent(at)
                        {
                            title = format!("{}\\{title}", tree.name(parent));
                            at = parent;
                        }
                        let name = elided(&painter, &title, font(12.0), INK, r.width() - 14.0 - size.size().x);
                        let name_width = name.size().x;
                        painter.galley(pos2(r.min.x + 5.0, r.min.y + 1.0), name, INK);
                        if r.width() > name_width + size.size().x + 16.0 {
                            painter.galley(pos2(r.min.x + 5.0 + name_width + 8.0, r.min.y + 1.5), size, INK2);
                        }
                    }
                }
                TileKind::Rest => {
                    painter.rect_filled(r, 0.0, REST);
                }
                TileKind::Block => {
                    let radius = if r.width().min(r.height()) >= 8.0 { 2.0 } else { 0.0 };
                    painter.rect_filled(r, radius, kind_colour(tree.kind(tile.node)));
                    if r.width() >= 56.0 && r.height() >= 20.0 {
                        let clipped = painter.with_clip_rect(r);
                        let name = elided(&clipped, tree.name(tile.node), font(12.5), Color32::WHITE, r.width() - 8.0);
                        clipped.galley(r.min + vec2(4.0, 2.0), name, Color32::WHITE);
                        if r.height() >= 38.0 {
                            clipped.text(r.min + vec2(4.0, 18.0), Align2::LEFT_TOP, fmt::bytes(tree.size(tile.node)), font(11.5), Color32::from_white_alpha(215));
                        }
                    }
                }
            }
        }

        // The selected item, or the nearest folder above it that has a tile of its own.
        let mut at = self.selected;
        while let Some(node) = at {
            if node == self.focus {
                break;
            }
            if let Some(tile) = self.tiles.iter().rev().find(|t| t.node == node && t.kind != TileKind::Rest) {
                let r = to_egui(tile.rect);
                painter.rect_stroke(r.expand(1.0), 3.0, Stroke::new(1.0, Color32::BLACK), StrokeKind::Outside);
                painter.rect_stroke(r, 2.0, Stroke::new(2.0, Color32::WHITE), StrokeKind::Inside);
                break;
            }
            at = tree.parent(node);
        }

        let hovered = resp.hover_pos().and_then(|p| treemap::hit(&self.tiles, p.x, p.y)).copied().filter(|t| t.depth > 0);
        if let Some(tile) = hovered {
            painter.rect_stroke(to_egui(tile.rect), 2.0, Stroke::new(1.5, Color32::from_white_alpha(220)), StrokeKind::Inside);
        }
        if resp.clicked()
            && let Some(tile) = hovered
        {
            actions.push(Action::Reveal(tile.node));
        }
        if resp.double_clicked()
            && let Some(tile) = hovered
        {
            // Step one folder closer to what was clicked.
            let step = if tile.node == self.focus { None } else { tree.child_towards(self.focus, tile.node) };
            if let Some(step) = step.filter(|s| tree.is_dir(*s) && !tree.children(*s).is_empty()) {
                actions.push(Action::Zoom(step));
            }
        }
        if resp.secondary_clicked() {
            self.menu_node = hovered.map(|t| t.node);
        }
        let (focus, menu_node) = (self.focus, self.menu_node);
        resp.context_menu(|ui| {
            if let Some(node) = menu_node {
                ui.label(RichText::new(tree.name(node)).strong());
                item_menu(ui, tree, node, actions);
            }
            if let Some(parent) = tree.parent(focus)
                && ui.button("Zoom out").clicked()
            {
                actions.push(Action::Zoom(parent));
                ui.close();
            }
        });
        let resp = if let Some(tile) = hovered {
            resp.on_hover_ui_at_pointer(|ui| {
                ui.set_max_width(460.0);
                let rest = tile.kind == TileKind::Rest;
                if rest {
                    ui.label(RichText::new(format!("Smaller items in {}", tree.name(tile.node))).strong().color(INK));
                } else {
                    ui.label(RichText::new(tree.name(tile.node)).strong().color(INK));
                    let detail = if tree.is_dir(tile.node) {
                        format!("{}  ·  {} files  ·  {} of this map", fmt::bytes(tree.size(tile.node)), fmt::count(u64::from(tree.node(tile.node).files)), fmt::percent(tree.size(tile.node), tree.size(focus)))
                    } else {
                        format!("{}  ·  {} of this map", fmt::bytes(tree.size(tile.node)), fmt::percent(tree.size(tile.node), tree.size(focus)))
                    };
                    ui.label(detail);
                    if tree.kind(tile.node) != Kind::Other {
                        ui.label(RichText::new(if tree.is_dir(tile.node) { format!("Mostly {}", tree.kind(tile.node).label().to_lowercase()) } else { tree.kind(tile.node).label().to_owned() }).color(INK2));
                    }
                }
                ui.label(RichText::new(tree.path(tile.node)).color(INK2));
            })
        } else {
            resp
        };
        let _ = resp;

        // A fixed line under the map, so the details are readable without waiting on a tooltip.
        let strip = Rect::from_min_max(pos2(available.min.x, map_rect.max.y + 3.0), available.max);
        ui.allocate_rect(strip, Sense::hover());
        let strip_painter = ui.painter_at(strip);
        let text = match hovered {
            Some(tile) if tile.kind == TileKind::Rest => format!("Smaller items in {}", tree.path(tile.node)),
            Some(tile) => format!("{}   {}", fmt::bytes(tree.size(tile.node)), tree.path(tile.node)),
            None => "Click a block to select it  ·  double-click to zoom into a folder  ·  right-click for more  ·  Backspace zooms out".to_owned(),
        };
        let galley = elided(&strip_painter, &text, font(12.5), INK2, strip.width() - 8.0);
        strip_painter.galley(pos2(strip.min.x + 2.0, strip.center().y - galley.size().y / 2.0), galley, INK2);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.frames += 1;
        if self.icon.is_none() {
            let image = egui::ColorImage::from_rgba_unmultiplied([96, 96], &crate::icon::rgba(96));
            self.icon = Some(ctx.load_texture("icon", image, egui::TextureOptions::LINEAR));
        }
        if self.frames == 2
            && let Some(path) = self.dev.scan.take()
        {
            self.start_scan(&ctx, &path);
        }
        self.poll(&ctx);
        if let Some(dropped) = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty())) {
            // Dropping a file means "the folder it is in".
            let dir = if dropped.is_dir() { Some(dropped) } else { dropped.parent().map(Path::to_path_buf) };
            if let Some(dir) = dir {
                self.start_scan(&ctx, &dir);
            }
        }

        egui::Panel::top("bar").show(ui, |ui| self.top_bar(ui, &ctx));

        // The tree is lent out for the frame so the panels can read it while changing the rest.
        if let Some(tree) = self.tree.take() {
            let mut actions = Vec::new();
            self.keyboard(ui, &tree, &mut actions);
            egui::Panel::bottom("selection").show(ui, |ui| self.selection_bar(ui, &tree, &mut actions));
            let width = ui.available_width();
            egui::Panel::left("list").resizable(true).default_size((width * 0.47).max(420.0)).size_range(360.0..=(width - 300.0).max(360.0)).show(ui, |ui| self.list_pane(ui, &tree, &mut actions));
            egui::CentralPanel::default().show(ui, |ui| self.map_pane(ui, &tree, &mut actions));
            for action in actions {
                self.apply(&ctx, &tree, action);
            }
            // A new scan may have been started from the top bar this frame; don't put the old one back.
            if self.job.is_none() {
                self.tree = Some(tree);
                self.ready_frames += 1;
            }
        } else if self.job.is_some() {
            egui::CentralPanel::default().show(ui, |ui| self.scanning_screen(ui));
            if self.dev.during {
                self.ready_frames += 1;
            }
        } else {
            egui::CentralPanel::default().show(ui, |ui| self.start_screen(ui, &ctx));
            if self.dev.scan.is_none() {
                self.ready_frames += 1;
            }
        }

        if self.dev.snapshot.is_some() {
            if self.ready_frames > 8
                && let Some(path) = self.dev.snapshot.take()
            {
                let ctx2 = ctx.clone();
                ctx.request_screenshot(move |img| {
                    let [w, h] = img.resolution();
                    let rgba: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
                    if let Err(e) = image::save_buffer(&path, &rgba, w as u32, h as u32, image::ColorType::Rgba8) {
                        eprintln!("snapshot failed: {e}");
                    }
                    ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
                });
            }
            ctx.request_repaint();
        }
    }
}
