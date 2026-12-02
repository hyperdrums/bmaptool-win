#![windows_subsystem = "windows"]
#![forbid(unsafe_code)]
use bmaptool_win::{
    Error, disks,
    job::{self, Event, Level, MapInfo, Request, Target},
    layout,
};
use eframe::egui;
#[path = "gui/pop.rs"]
mod pop;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, channel},
    },
    time::Instant,
};

enum Msg {
    Ev(Event),
    Done(Result<(), Error>),
}

struct Running {
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    phase: String,
    total: u64,
    done: u64,
    since: Instant,
    dry_run: bool,
}

/// Result of the last dry-run consistency check for the current image/bmap.
enum Verify {
    Consistent(usize),
    Mismatch(Vec<(u64, u64)>),
    Failed(String),
}

type PartsResult = Result<Vec<disks::DiskPart>, String>;

struct App {
    elevated: bool,
    image: String,
    bmap: String,
    use_bmap: bool,
    readback: bool,
    disks: Vec<disks::Disk>,
    selected: Option<u32>,
    confirm: bool,
    running: Option<Running>,
    log: Vec<(Level, String)>,
    status: String,
    map: Option<Result<MapInfo, String>>,
    map_key: (String, String, bool),
    verify: Option<Verify>,
    parts: HashMap<u32, PartsResult>,
    parts_rx: Option<(u32, Receiver<PartsResult>)>,
}

fn icon(lv: Level) -> &'static str {
    match lv {
        Level::Info => "ℹ",
        Level::Ok => "✅",
        Level::Warn => "⚠",
        Level::Error => "❌",
    }
}
fn level_color(lv: Level) -> egui::Color32 {
    match lv {
        Level::Info => pop::MUTED,
        Level::Ok => pop::LIME,
        Level::Warn => pop::SOON,
        Level::Error => pop::DANGER_TEXT,
    }
}

fn gib(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1e9)
}

fn human(b: u64) -> String {
    const U: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{b} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}

const PALETTE: [(u8, u8, u8); 8] = [
    (66, 133, 244),
    (52, 168, 83),
    (251, 188, 5),
    (234, 67, 53),
    (171, 71, 188),
    (0, 172, 193),
    (255, 112, 67),
    (124, 179, 66),
];
fn pcolor(i: usize, a: f32) -> egui::Color32 {
    let (r, g, b) = PALETTE[i % PALETTE.len()];
    egui::Color32::from_rgba_unmultiplied(r, g, b, (a.clamp(0.0, 1.0) * 255.0) as u8)
}
const NO_PART: egui::Color32 = egui::Color32::from_rgb(150, 150, 160);

/// Map view: partition strip, data-density bar, progress marker, tables.
fn map_view(ui: &mut egui::Ui, m: &MapInfo, progress: Option<u64>, bad: &[(u64, u64)]) {
    let size = m.image_size.max(1);
    let pct = m.mapped as f64 * 100.0 / size as f64;
    if m.bmap.is_some() {
        ui.label(format!(
            "書き込むデータ {} / イメージ {}（{pct:.1}%） — 空き {} はスキップ、範囲 {} 個",
            human(m.mapped),
            human(m.image_size),
            human(m.image_size - m.mapped),
            m.spans.len()
        ));
    } else {
        ui.label(format!(
            "bmap なし: イメージ全体 {} を書き込み（空き領域も含む）",
            human(m.image_size)
        ));
    }
    if !m.has_image {
        ui.colored_label(
            pop::SOON,
            "bmap のみのプレビュー: イメージ未選択のためパーティション情報なし（書き込むにはイメージも選択）",
        );
    }
    let part_at = |off: u64| {
        m.parts
            .iter()
            .position(|p| off >= p.start && off < p.start + p.len)
    };
    let w = ui.available_width().max(200.0);
    let x_of = |rect: egui::Rect, off: u64| {
        rect.left() + (off as f64 / size as f64 * rect.width() as f64) as f32
    };

    // Partition strip.
    let (strip, _) = ui.allocate_exact_size(egui::vec2(w, 22.0), egui::Sense::hover());
    let painter = ui.painter_at(strip);
    painter.rect_filled(strip, 0.0, pop::ELEV);
    for (i, p) in m.parts.iter().enumerate() {
        let (x0, x1) = (
            x_of(strip, p.start),
            x_of(strip, p.start + p.len).max(x_of(strip, p.start) + 1.0),
        );
        let r = egui::Rect::from_x_y_ranges(x0..=x1, strip.y_range());
        painter.rect_filled(r, 0.0, pcolor(i, 0.85));
        let label = if p.name.is_empty() {
            format!("#{}", p.index)
        } else {
            p.name.clone()
        };
        let font = egui::FontId::proportional(12.0);
        let g = painter.layout_no_wrap(label.clone(), font.clone(), egui::Color32::BLACK);
        if g.size().x + 6.0 < r.width() {
            painter.with_clip_rect(r).text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                label,
                font,
                egui::Color32::BLACK,
            );
        }
    }

    // Data density bar.
    let (bar, resp) = ui.allocate_exact_size(egui::vec2(w, 30.0), egui::Sense::hover());
    let painter = ui.painter_at(bar);
    painter.rect_filled(bar, 0.0, egui::Color32::from_rgb(0x12, 0x12, 0x13));
    let cols = bar.width().max(1.0) as usize;
    let dens = layout::density(&m.spans, size, cols);
    for (c, d) in dens.iter().enumerate() {
        if *d <= 0.0 {
            continue;
        }
        let off = (c as f64 + 0.5) / cols as f64 * size as f64;
        let color = match part_at(off as u64) {
            Some(i) => pcolor(i, 0.35 + 0.65 * d),
            None => NO_PART.gamma_multiply(0.35 + 0.65 * d),
        };
        let x = bar.left() + c as f32;
        painter.rect_filled(
            egui::Rect::from_x_y_ranges(x..=x + 1.0, bar.y_range()),
            0.0,
            color,
        );
    }
    for &(a, l) in bad {
        let x0 = x_of(bar, a);
        let x1 = x_of(bar, a + l).max(x0 + 2.0);
        painter.rect_filled(
            egui::Rect::from_x_y_ranges(x0..=x1, bar.y_range()),
            0.0,
            pop::DANGER,
        );
    }
    if let Some(pos) = progress {
        let x = x_of(bar, pos);
        painter.line_segment(
            [egui::pos2(x, strip.top()), egui::pos2(x, bar.bottom())],
            egui::Stroke::new(2.0, pop::LIME),
        );
    }
    if let Some(hp) = resp.hover_pos() {
        let frac = ((hp.x - bar.left()) / bar.width()).clamp(0.0, 1.0) as f64;
        let off = (frac * size as f64) as u64;
        let c = ((frac * cols as f64) as usize).min(cols.saturating_sub(1));
        let part = part_at(off)
            .map(|i| {
                let p = &m.parts[i];
                format!("#{} {} ({})", p.index, p.name, p.kind)
            })
            .unwrap_or_else(|| "パーティション外".into());
        resp.on_hover_text_at_pointer(format!(
            "オフセット {} (0x{off:X})\n{part}\nこの付近のデータ率 {:.0}%",
            human(off),
            dens.get(c).copied().unwrap_or(0.0) * 100.0
        ));
    }
    ui.horizontal(|ui| {
        ui.label(pop::caption("0"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(pop::caption(human(m.image_size)));
            ui.add_space(8.0);
            ui.label(pop::caption(
                "← 濃いほどデータが詰まっている、暗い部分はスキップ。バーにマウスを乗せると詳細",
            ));
        });
    });

    // Partition table.
    let table = match m.table {
        layout::Table::Gpt => "GPT",
        layout::Table::Mbr => "MBR",
        layout::Table::None if !m.has_image => "—（イメージ未選択）",
        layout::Table::None => "パーティション表なし/不明",
    };
    ui.add_space(4.0);
    ui.label(format!("パーティション: {table}"));
    let mut in_parts = 0;
    if m.has_image {
        egui::ScrollArea::horizontal()
            .id_salt("parts_scroll")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                egui::Grid::new("parts")
                    .striped(true)
                    .spacing([14.0, 4.0])
                    .show(ui, |ui| {
                        for h in [
                            "",
                            "#",
                            "名前",
                            "種類",
                            "開始",
                            "サイズ",
                            "書き込むデータ",
                            "使用率",
                        ] {
                            ui.strong(h);
                        }
                        ui.end_row();
                        for (i, p) in m.parts.iter().enumerate() {
                            let used = layout::overlap(&m.spans, p.start, p.len);
                            in_parts += used;
                            let (r, _) = ui
                                .allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                            ui.painter().rect_filled(r, 2.0, pcolor(i, 1.0));
                            ui.label(p.index.to_string());
                            ui.label(&p.name);
                            ui.label(&p.kind);
                            ui.label(human(p.start));
                            ui.label(human(p.len));
                            ui.label(human(used));
                            ui.label(format!("{:.1}%", used as f64 * 100.0 / p.len.max(1) as f64));
                            ui.end_row();
                        }
                        let rest = m.mapped.saturating_sub(in_parts);
                        if rest > 0 {
                            let (r, _) = ui
                                .allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                            ui.painter().rect_filled(r, 2.0, NO_PART);
                            ui.label("—");
                            ui.label("パーティション外");
                            ui.label("パーティション表・ブート領域など");
                            ui.label("");
                            ui.label("");
                            ui.label(human(rest));
                            ui.label("");
                            ui.end_row();
                        }
                    });
            });
    }
    egui::CollapsingHeader::new(format!("範囲一覧（{} 個）", m.spans.len()))
        .id_salt("ranges")
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(160.0)
                .id_salt("ranges_scroll")
                .show(ui, |ui| {
                    for (a, l) in m.spans.iter().take(2000) {
                        ui.monospace(format!(
                            "0x{a:010X}  {:>10}  ({})",
                            human(*l),
                            part_at(*a).map(|i| m.parts[i].name.as_str()).unwrap_or("-")
                        ));
                    }
                    if m.spans.len() > 2000 {
                        ui.small(format!("…ほか {} 個", m.spans.len() - 2000));
                    }
                });
        });
}

fn hatch(painter: &egui::Painter, r: egui::Rect) {
    painter.rect_filled(r, 0.0, egui::Color32::from_rgb(0x26, 0x26, 0x28));
    let stroke = egui::Stroke::new(1.0, pop::LINE);
    let mut x = r.left() - r.height();
    while x < r.right() {
        painter.line_segment(
            [
                egui::pos2(x, r.bottom()),
                egui::pos2(x + r.height(), r.top()),
            ],
            stroke,
        );
        x += 8.0;
    }
}

/// Before/after view of the selected disk at disk scale.
fn disk_view(ui: &mut egui::Ui, d: &disks::Disk, before: Option<&PartsResult>, m: &MapInfo) {
    let size = d.size.max(1);
    let label_w = 64.0;
    let w = (ui.available_width() - label_w - 8.0).max(200.0);
    let x_of = |r: egui::Rect, off: u64| {
        r.left() + (off.min(size) as f64 / size as f64 * r.width() as f64) as f32
    };
    let font = egui::FontId::proportional(12.0);
    let seg_label = |p: &egui::Painter, r: egui::Rect, s: &str, c: egui::Color32| {
        if p.layout_no_wrap(s.into(), font.clone(), c).size().x + 6.0 < r.width() {
            p.with_clip_rect(r)
                .text(r.center(), egui::Align2::CENTER_CENTER, s, font.clone(), c);
        }
    };

    // Current layout.
    let mut tip_now = String::new();
    ui.horizontal(|ui| {
        ui.add_sized([label_w, 26.0], egui::Label::new("現在"));
        let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 26.0), egui::Sense::hover());
        let p = ui.painter_at(r);
        p.rect_filled(r, 0.0, pop::ELEV);
        match before {
            Some(Ok(parts)) => {
                for (i, q) in parts.iter().enumerate() {
                    let (x0, x1) = (x_of(r, q.offset), x_of(r, q.offset + q.size));
                    let s = egui::Rect::from_x_y_ranges(x0..=x1.max(x0 + 2.0), r.y_range());
                    let g = if i % 2 == 0 { 0x5A } else { 0x72 };
                    p.rect_filled(s, 0.0, egui::Color32::from_gray(g));
                    p.line_segment(
                        [s.left_top(), s.left_bottom()],
                        egui::Stroke::new(2.0, pop::BG),
                    );
                    let name = format!("{} {} {}", q.letter, q.label, q.fs)
                        .trim()
                        .to_owned();
                    seg_label(
                        &p,
                        s,
                        if name.is_empty() { &q.kind } else { &name },
                        pop::TEXT,
                    );
                }
                if let Some(hp) = resp.hover_pos() {
                    let off = ((hp.x - r.left()) / r.width()).clamp(0.0, 1.0) as f64 * size as f64;
                    tip_now = parts
                        .iter()
                        .find(|q| off as u64 >= q.offset && (off as u64) < q.offset + q.size)
                        .map(|q| {
                            format!(
                                "パーティション {} {} {} {} ({})\n{} 〜 {}",
                                q.number,
                                q.letter,
                                q.label,
                                q.fs,
                                q.kind,
                                human(q.offset),
                                human(q.offset + q.size)
                            )
                        })
                        .unwrap_or_else(|| "未割り当て".into());
                }
            }
            Some(Err(e)) => seg_label(&p, r, &format!("取得失敗: {e}"), pop::DANGER_TEXT),
            None => seg_label(&p, r, "読み込み中…", pop::MUTED),
        }
        if !tip_now.is_empty() {
            resp.on_hover_text_at_pointer(&tip_now);
        }
    });

    // After writing.
    let img_end = m.image_size.min(size);
    let wipe_start = d.size.saturating_sub(1 << 20).max(m.image_size);
    ui.horizontal(|ui| {
        ui.add_sized([label_w, 26.0], egui::Label::new("書き込み後"));
        let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 26.0), egui::Sense::hover());
        let p = ui.painter_at(r);
        let xi = x_of(r, img_end).max(r.left() + 3.0);
        hatch(&p, egui::Rect::from_x_y_ranges(xi..=r.right(), r.y_range()));
        let img = egui::Rect::from_x_y_ranges(r.left()..=xi, r.y_range());
        p.rect_filled(img, 0.0, NO_PART);
        for (i, q) in m.parts.iter().enumerate() {
            let (x0, x1) = (x_of(r, q.start), x_of(r, q.start + q.len));
            p.rect_filled(
                egui::Rect::from_x_y_ranges(x0..=x1.max(x0 + 1.0), r.y_range()),
                0.0,
                pcolor(i, 0.9),
            );
        }
        seg_label(
            &p,
            img,
            &format!("イメージ {}", human(m.image_size)),
            egui::Color32::BLACK,
        );
        let rest = egui::Rect::from_x_y_ranges(xi..=r.right(), r.y_range());
        seg_label(&p, rest, "パーティションなし（旧データ残存）", pop::MUTED);
        if wipe_start < d.size {
            let xw = x_of(r, wipe_start).min(r.right() - 2.0);
            p.rect_filled(
                egui::Rect::from_x_y_ranges(xw..=r.right(), r.y_range()),
                0.0,
                pop::DANGER,
            );
        }
        if let Some(hp) = resp.hover_pos() {
            let off = (((hp.x - r.left()) / r.width()).clamp(0.0, 1.0) as f64 * size as f64) as u64;
            let t = if off < m.image_size {
                m.parts
                    .iter()
                    .find(|q| off >= q.start && off < q.start + q.len)
                    .map(|q| format!("イメージ: #{} {} ({})", q.index, q.name, q.kind))
                    .unwrap_or_else(|| "イメージ: パーティション外".into())
            } else if off >= wipe_start {
                "末尾ゼロクリア（旧バックアップ GPT の除去）".into()
            } else {
                "書き込まない領域: パーティションなし・旧データは残る".into()
            };
            resp.on_hover_text_at_pointer(format!("{}\n{t}", human(off)));
        }
    });
    ui.horizontal(|ui| {
        ui.add_space(label_w + 8.0);
        ui.label(pop::caption("0"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(pop::caption(format!("{} ({})", human(d.size), d.path())));
        });
    });

    // Plain-language notes, each prefixed with its level icon.
    let note = |ui: &mut egui::Ui, lv: Level, text: String| {
        ui.colored_label(level_color(lv), format!("{} {text}", icon(lv)));
    };
    if m.image_size > d.size {
        note(
            ui,
            Level::Error,
            format!(
                "容量不足: イメージ {} > ディスク {}",
                human(m.image_size),
                human(d.size)
            ),
        );
        return;
    }
    note(
        ui,
        Level::Info,
        format!(
            "ディスク先頭 {}（容量の {:.1}%）にイメージを書き込み、パーティション構成はイメージのものになる",
            human(m.image_size),
            m.image_size as f64 * 100.0 / size as f64
        ),
    );
    if let Some(Ok(parts)) = before
        && !parts.is_empty()
    {
        let letters: Vec<_> = parts
            .iter()
            .filter(|q| !q.letter.is_empty())
            .map(|q| q.letter.as_str())
            .collect();
        note(
            ui,
            Level::Warn,
            format!(
                "現在のパーティション {} 個{}は失われる",
                parts.len(),
                if letters.is_empty() {
                    String::new()
                } else {
                    format!("（{}）", letters.join(", "))
                }
            ),
        );
    }
    if m.bmap.is_some() && m.mapped < m.image_size {
        note(
            ui,
            Level::Info,
            format!(
                "イメージ内の空き {} は書き換えない（ファイルシステム上は未使用領域なので通常問題なし）",
                human(m.image_size - m.mapped)
            ),
        );
    }
    let rest = d.size - m.image_size;
    if rest > 0 {
        note(
            ui,
            Level::Warn,
            format!(
                "残り {} はパーティションなし（未割り当て、旧データは残る）",
                human(rest)
            ),
        );
        if rest >= 1 << 20 {
            note(
                ui,
                Level::Warn,
                "末尾 1 MiB をゼロクリア（赤、旧バックアップ GPT の除去）".into(),
            );
        }
        if m.table == layout::Table::Gpt {
            note(
                ui,
                Level::Info,
                "GPT のバックアップヘッダはイメージ末尾に残る（ディスク末尾ではない）".into(),
            );
        }
    }
}

impl App {
    fn new() -> Self {
        let mut app = Self {
            elevated: disks::is_elevated(),
            image: String::new(),
            bmap: String::new(),
            use_bmap: true,
            readback: true,
            disks: Vec::new(),
            selected: None,
            confirm: false,
            running: None,
            log: Vec::new(),
            status: "イメージと書き込み先を選択".into(),
            map: None,
            map_key: Default::default(),
            verify: None,
            parts: HashMap::new(),
            parts_rx: None,
        };
        app.refresh();
        if let Some(p) = std::env::args_os().nth(1).map(PathBuf::from) {
            if p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("bmap"))
            {
                app.set_bmap(p);
            } else {
                app.set_image(p);
            }
        }
        app
    }
    fn refresh(&mut self) {
        self.parts.clear();
        match disks::inventory() {
            Ok(d) => {
                self.disks = d;
                if !self.selected.is_some_and(|n| {
                    self.disks
                        .iter()
                        .any(|d| d.number == n && d.blocked().is_none())
                }) {
                    self.selected = self
                        .disks
                        .iter()
                        .find(|d| d.blocked().is_none())
                        .map(|d| d.number);
                }
            }
            Err(Error(_, m)) => self
                .log
                .push((Level::Error, format!("ディスク一覧の取得に失敗: {m}"))),
        }
    }
    fn disk(&self) -> Option<&disks::Disk> {
        self.disks.iter().find(|d| Some(d.number) == self.selected)
    }
    fn set_image(&mut self, p: PathBuf) {
        self.image = p.display().to_string();
        match job::default_bmap(&p) {
            Some(b) => {
                self.bmap = b.display().to_string();
                self.use_bmap = true;
            }
            None => {
                self.bmap.clear();
                self.use_bmap = false;
            }
        }
    }
    fn start(&mut self, ctx: &egui::Context, dry_run: bool) {
        let Some(disk) = self.disk().cloned() else {
            return;
        };
        let req = Request {
            image: PathBuf::from(self.image.trim()),
            bmap: (self.use_bmap && !self.bmap.trim().is_empty())
                .then(|| PathBuf::from(self.bmap.trim())),
            nobmap: !self.use_bmap,
            target: Target::Disk(disk.clone()),
            dry_run,
            readback: self.readback,
        };
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let c = cancel.clone();
        let ctx2 = ctx.clone();
        self.log.push((
            Level::Info,
            format!(
                "{}開始: {} → {}",
                if dry_run {
                    "検証のみ "
                } else {
                    "書き込み "
                },
                self.image.trim(),
                disk.path()
            ),
        ));
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let ctx3 = ctx2.clone();
            let r = job::run(&req, &c, move |e| {
                let _ = tx2.send(Msg::Ev(e));
                ctx3.request_repaint();
            });
            let _ = tx.send(Msg::Done(r));
            ctx2.request_repaint();
        });
        self.running = Some(Running {
            rx,
            cancel,
            phase: "準備中".into(),
            total: 0,
            done: 0,
            since: Instant::now(),
            dry_run,
        });
        if dry_run {
            self.verify = None;
        }
        self.status = "実行中".into();
    }
    /// Loads the selected disk's current partitions in the background.
    fn poll_parts(&mut self, ctx: &egui::Context) {
        if let Some((n, rx)) = &self.parts_rx
            && let Ok(r) = rx.try_recv()
        {
            self.parts.insert(*n, r);
            self.parts_rx = None;
        }
        let Some(n) = self.selected else { return };
        if self.parts_rx.is_none() && !self.parts.contains_key(&n) {
            let (tx, rx) = channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(disks::partitions(n).map_err(|Error(_, m)| m));
                ctx.request_repaint();
            });
            self.parts_rx = Some((n, rx));
        }
    }
    /// Reloads the map view when image / bmap selection changes.
    fn reload_map(&mut self) {
        let key = (
            self.image.trim().to_owned(),
            self.bmap.trim().to_owned(),
            self.use_bmap,
        );
        if key == self.map_key {
            return;
        }
        self.map_key = key.clone();
        self.verify = None;
        self.map = if !key.0.is_empty() {
            let bmap = (key.2 && !key.1.is_empty()).then(|| PathBuf::from(&key.1));
            Some(
                job::load_map(&PathBuf::from(&key.0), bmap.as_deref(), !key.2)
                    .map_err(|Error(_, m)| m),
            )
        } else if key.2 && !key.1.is_empty() {
            Some(job::load_bmap_only(&PathBuf::from(&key.1)).map_err(|Error(_, m)| m))
        } else {
            None
        };
    }
    /// Sets the bmap; fills in the image from the bmap name when none is chosen.
    fn set_bmap(&mut self, p: PathBuf) {
        if self.image.trim().is_empty()
            && let Some(img) = job::image_for_bmap(&p)
        {
            self.image = img.display().to_string();
        }
        self.bmap = p.display().to_string();
        self.use_bmap = true;
    }
    fn pump(&mut self) {
        let Some(run) = &mut self.running else {
            return;
        };
        let mut finished = None;
        while let Ok(m) = run.rx.try_recv() {
            match m {
                Msg::Ev(Event::Phase { name, total }) => {
                    run.phase = name.into();
                    run.total = total;
                    run.done = 0;
                    run.since = Instant::now();
                }
                Msg::Ev(Event::Advance(n)) => run.done += n,
                Msg::Ev(Event::Log(lv, l)) => self.log.push((lv, l)),
                Msg::Ev(Event::Consistent(n)) => self.verify = Some(Verify::Consistent(n)),
                Msg::Ev(Event::Mismatch(s)) => self.verify = Some(Verify::Mismatch(s)),
                Msg::Done(r) => finished = Some(r),
            }
        }
        if let Some(r) = finished {
            if run.dry_run
                && self.verify.is_none()
                && let Err(Error(2 | 3, m)) = &r
            {
                self.verify = Some(Verify::Failed(m.clone()));
            }
            self.running = None;
            let (lv, msg) = match r {
                Ok(()) => (Level::Ok, "完了".to_owned()),
                Err(Error(code, m)) if code == job::CANCELLED => (Level::Warn, m),
                Err(Error(_, m)) => (Level::Error, format!("エラー: {m}")),
            };
            self.status = format!("{} {msg}", icon(lv));
            self.log.push((lv, msg));
            self.refresh();
        }
    }
}

fn relaunch_elevated() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = exe.display().to_string().replace('\'', "''");
    std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &format!("Start-Process -FilePath '{exe}' -Verb RunAs"),
        ])
        .status()
        .is_ok_and(|s| s.success())
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        self.pump();
        let busy = self.running.is_some();
        if !busy {
            let dropped: Vec<PathBuf> = ctx.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path().to_path_buf())
                    .collect()
            });
            for p in dropped {
                if p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("bmap"))
                {
                    self.set_bmap(p);
                } else {
                    self.set_image(p);
                }
            }
        }
        self.reload_map();
        self.poll_parts(ctx);
        if busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }

        egui::Panel::top("title")
            .exact_size(48.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(pop::BG))
            .show(root, |ui| {
                pop::title_band(
                    ui,
                    &format!("SD CARD WRITER  v{}", env!("CARGO_PKG_VERSION")),
                );
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(pop::BG).inner_margin(egui::Margin {
                left: 12,
                right: 6,
                top: 10,
                bottom: 0,
            }))
            .show(root, |ui| {
          egui::ScrollArea::vertical().id_salt("main").auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(2.0);
            ui.set_width(ui.available_width() - 10.0);
            if !self.elevated {
                pop::alert(ui, |ui| {
                    ui.colored_label(
                        pop::DANGER_TEXT,
                        "⚠ 管理者権限なし: 物理ディスクへの書き込みには昇格が必要",
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if pop::button(ui, "管理者として再起動", pop::Kind::Normal).clicked()
                            && relaunch_elevated()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                });
                ui.add_space(10.0);
            }

            pop::section(ui, "01", "イメージと書き込み先", |ui| {
            ui.label(pop::caption("イメージや .bmap をウィンドウにドラッグ＆ドロップしても選べる"));
            ui.add_space(4.0);
            ui.add_enabled_ui(!busy, |ui| {
                let field_w = (ui.available_width() - 210.0).clamp(240.0, 620.0);
                egui::Grid::new("form")
                    .num_columns(3)
                    .spacing([10.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("イメージ");
                        ui.add(egui::TextEdit::singleline(&mut self.image).desired_width(field_w));
                        if pop::button(ui, "参照…", pop::Kind::Normal).clicked()
                            && let Some(p) = rfd::FileDialog::new()
                                .add_filter(
                                    "ディスクイメージ",
                                    &["wic", "img", "raw", "bin", "iso"],
                                )
                                .add_filter("すべて", &["*"])
                                .pick_file()
                        {
                            self.set_image(p);
                        }
                        ui.end_row();

                        pop::check(ui, &mut self.use_bmap, "bmap");
                        ui.add_enabled(
                            self.use_bmap,
                            egui::TextEdit::singleline(&mut self.bmap)
                                .desired_width(field_w)
                                .hint_text("空欄ならイメージ名 + .bmap"),
                        );
                        if pop::button_enabled(ui, self.use_bmap, "参照…", pop::Kind::Normal)
                            .clicked()
                            && let Some(p) = rfd::FileDialog::new()
                                .add_filter("bmap", &["bmap"])
                                .pick_file()
                        {
                            self.set_bmap(p);
                        }
                        ui.end_row();

                        ui.label("書き込み先");
                        let text = self
                            .disk()
                            .map(|d| {
                                format!(
                                    "Disk {} — {} ({}, {})",
                                    d.number,
                                    d.name(),
                                    d.bus(),
                                    gib(d.size)
                                )
                            })
                            .unwrap_or_else(|| "書き込み可能な USB/SD ディスクなし".into());
                        egui::ComboBox::from_id_salt("disk")
                            .width(field_w)
                            .selected_text(text)
                            .show_ui(ui, |ui| {
                                for d in &self.disks {
                                    let label = format!(
                                        "Disk {} — {} ({}, {}){}",
                                        d.number,
                                        d.name(),
                                        d.bus(),
                                        gib(d.size),
                                        d.blocked()
                                            .map(|w| format!("  [対象外: {w}]"))
                                            .unwrap_or_default()
                                    );
                                    ui.add_enabled_ui(d.blocked().is_none(), |ui| {
                                        ui.selectable_value(
                                            &mut self.selected,
                                            Some(d.number),
                                            label,
                                        );
                                    });
                                }
                            });
                        if pop::button(ui, "🔄 更新", pop::Kind::Normal).clicked() {
                            self.refresh();
                        }
                        ui.end_row();

                        ui.label("");
                        pop::check(ui, &mut self.readback, "書き込み後に読み戻して SHA-256 検証");
                        ui.end_row();
                    });
            });

            ui.add_space(10.0);
            let ready = !busy && self.disk().is_some() && !self.image.trim().is_empty();
            ui.horizontal(|ui| {
                if pop::button_enabled(ui, ready, "検証のみ (dry-run)", pop::Kind::Normal).clicked() {
                    self.start(ctx, true);
                }
                ui.add_space(4.0);
                if pop::button_enabled(ui, ready && self.elevated, "💾 書き込み", pop::Kind::Danger)
                    .clicked()
                {
                    self.confirm = true;
                }
                if let Some(run) = &self.running {
                    ui.add_space(4.0);
                    if pop::button(ui, "⏹ キャンセル", pop::Kind::Normal).clicked() {
                        run.cancel.store(true, Ordering::Relaxed);
                    }
                }
            });
            });

            if let Some(map) = &self.map {
                pop::section(ui, "02", "イメージマップ", |ui| match map {
                        Ok(m) => {
                            let mut bad: &[(u64, u64)] = &[];
                            if m.bmap.is_some() && m.has_image {
                                match &self.verify {
                                    None => {
                                        ui.colored_label(pop::MUTED, "🔍 整合性: bmap の構造・チェックサム、イメージサイズは OK。全範囲の SHA-256 照合は「検証のみ」で実行");
                                    }
                                    Some(Verify::Consistent(n)) => {
                                        ui.colored_label(
                                            pop::LIME,
                                            format!("✅ wic と bmap は整合（{n} 範囲すべて SHA-256 一致）"),
                                        );
                                    }
                                    Some(Verify::Mismatch(s)) => {
                                        bad = s;
                                        ui.colored_label(pop::DANGER_TEXT, format!(
                                            "❌ wic と bmap が不整合: {} / {} 範囲で SHA-256 不一致（マップに赤で表示）。別ビルドの組み合わせか、イメージが壊れている可能性",
                                            s.len(), m.spans.len()
                                        ));
                                        for (a, l) in s.iter().take(5) {
                                            let part = m.parts.iter().find(|q| *a >= q.start && *a < q.start + q.len)
                                                .map(|q| format!("#{} {}", q.index, q.name)).unwrap_or_else(|| "パーティション外".into());
                                            ui.label(pop::caption(format!("   offset {} (0x{a:X}), {} — {part}", human(*a), human(*l))));
                                        }
                                        if s.len() > 5 {
                                            ui.label(pop::caption(format!("   …ほか {} 範囲（ログ参照）", s.len() - 5)));
                                        }
                                    }
                                    Some(Verify::Failed(e)) => {
                                        ui.colored_label(pop::DANGER_TEXT, format!("❌ 検証エラー: {e}"));
                                    }
                                }
                            }
                            let pos = self
                                .running
                                .as_ref()
                                .filter(|r| r.phase != "準備中")
                                .and_then(|r| layout::position(&m.spans, r.done));
                            map_view(ui, m, pos, bad);
                        }
                        Err(e) => {
                            ui.colored_label(pop::DANGER_TEXT, format!("❌ 整合性エラー: {e}"));
                        }
                    });
                if let (Ok(m), Some(d)) = (map, self.disk())
                    && m.has_image
                {
                    pop::section(
                        ui,
                        "03",
                        &format!("書き込み後のディスク（プレビュー: Disk {}）", d.number),
                        |ui| disk_view(ui, d, self.parts.get(&d.number), m),
                    );
                }
            }

            pop::section(ui, "04", "進行状況とログ", |ui| {
            if let Some(run) = &self.running {
                let frac = if run.total > 0 {
                    run.done as f32 / run.total as f32
                } else {
                    0.0
                };
                let secs = run.since.elapsed().as_secs_f64().max(0.001);
                pop::progress(ui, frac);
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {} / {}  ({:.1} MiB/s)",
                        run.phase,
                        gib(run.done),
                        gib(run.total),
                        run.done as f64 / secs / 1048576.0
                    ))
                    .monospace(),
                );
            } else if self.status.is_empty() {
                ui.label(pop::caption("待機中 — イメージと書き込み先を選んで実行"));
            } else {
                ui.label(egui::RichText::new(&self.status).font(egui::FontId::new(14.0, pop::bold())));
            }
            ui.add_space(6.0);
            let log_bg = ui.painter().add(egui::Shape::Noop);
            let r = egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .id_salt("log")
                        .stick_to_bottom(true)
                        .max_height(180.0)
                        .min_scrolled_height(120.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            if self.log.is_empty() {
                                ui.label(pop::caption("ログはまだない"));
                            }
                            for (lv, l) in &self.log {
                                ui.label(
                                    egui::RichText::new(format!("{} {l}", icon(*lv)))
                                        .monospace()
                                        .color(level_color(*lv)),
                                );
                            }
                        });
                })
                .response
                .rect;
            ui.painter().set(log_bg, pop::cut_shape(r, pop::CUT_SM, pop::BG));
            });
          });
        });

        if self.confirm {
            let info = self
                .disk()
                .map(|d| format!("{}\n{} ({}, {})", d.path(), d.name(), d.bus(), gib(d.size)))
                .unwrap_or_default();
            let mut go = false;
            let mut close = false;
            egui::Window::new("消去の確認")
                .title_bar(false)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .frame(
                    egui::Frame::window(&ctx.global_style())
                        .fill(pop::PANEL)
                        .stroke(egui::Stroke::new(2.0, pop::DANGER))
                        .inner_margin(egui::Margin::same(16)),
                )
                .show(ctx, |ui| {
                    ui.label(
                        egui::RichText::new("⚠ 消去の確認")
                            .font(egui::FontId::new(16.0, pop::bold()))
                            .color(pop::DANGER_TEXT),
                    );
                    ui.add_space(6.0);
                    ui.label("次のディスクの内容はすべて失われます。");
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(info).monospace().color(pop::TEXT));
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if pop::button(ui, "消去して書き込む", pop::Kind::Danger).clicked()
                        {
                            go = true;
                        }
                        ui.add_space(4.0);
                        if pop::button(ui, "キャンセル", pop::Kind::Normal).clicked() {
                            close = true;
                        }
                    });
                });
            if go {
                self.confirm = false;
                self.start(ctx, false);
            } else if close {
                self.confirm = false;
            }
        }
    }
}

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960.0, 900.0])
            .with_min_inner_size([640.0, 480.0])
            .with_title("bmaptool-win"),
        ..Default::default()
    };
    eframe::run_native(
        "bmaptool-win",
        opts,
        Box::new(|cc| {
            pop::apply(&cc.egui_ctx);
            Ok(Box::new(App::new()))
        }),
    )
}
