//! Isaac Sync 2: keeps Binding of Isaac saves the same on every PC, with a macOS-style window.
//! IsaacSyncSetup.exe installs; the installed IsaacSync.exe logs in, syncs, plays and records sessions.
mod config;
mod sync;

use eframe::egui::{self, Align, Color32, Rounding, FontId, Layout, RichText, Sense, Stroke, Vec2};
use std::sync::{Arc, Mutex};
use sync::{Client, Session};

const ACCENT: Color32 = Color32::from_rgb(10, 132, 255);

fn main() {
    let exe = std::env::current_exe().unwrap_or_default();
    if exe.file_name().map(|n| n.to_string_lossy().to_lowercase().contains("setup")).unwrap_or(false) {
        install(&exe);
        return;
    }
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Isaac Sync")
            .with_inner_size([860.0, 560.0])
            .with_min_inner_size([720.0, 480.0])
            .with_decorations(false)
            .with_transparent(true),
        ..Default::default()
    };
    let _ = eframe::run_native("Isaac Sync", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))));
}

// ---------------------------------------------------------------- install + update

fn install(self_exe: &std::path::Path) {
    let start = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("Programs");
    let Some(folder) = rfd::FileDialog::new().set_title("Choose where to install Isaac Sync").set_directory(start).pick_folder() else { return };
    let dir = folder.join("Isaac Sync");
    let exe = dir.join("IsaacSync.exe");
    if std::fs::create_dir_all(&dir).and_then(|_| std::fs::copy(self_exe, &exe)).is_err() {
        rfd::MessageDialog::new().set_title("Isaac Sync").set_description("Couldn't install there (it may need admin). Pick a folder inside your own user folder, like Documents.").show();
        return;
    }
    // desktop + start menu shortcuts, the same way Windows' own scripts make them
    let ps = format!(
        "$s=New-Object -ComObject WScript.Shell; foreach($p in [Environment]::GetFolderPath('Desktop'),[Environment]::GetFolderPath('Programs')){{ $l=$s.CreateShortcut((Join-Path $p 'Isaac Sync.lnk')); $l.TargetPath='{0}'; $l.WorkingDirectory='{1}'; $l.Save() }}",
        exe.display(), dir.display());
    let _ = hidden("powershell", &["-NoProfile", "-Command", &ps]).status();
    rfd::MessageDialog::new().set_title("Isaac Sync").set_description(format!("Installed to {}.\n\nOpen \"Isaac Sync\" from your desktop.", dir.display())).show();
    let _ = std::process::Command::new(&exe).spawn();
}

fn hidden(cmd: &str, args: &[&str]) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new(cmd);
    c.args(args).creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    c
}

/// If GitHub has a newer release: download it, swap it in for this exe (a running exe can be renamed,
/// not overwritten) and start it. Returns true when the caller should exit. Never blocks playing.
fn self_update(status: &dyn Fn(String)) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let old = exe.with_extension("exe.old");
    let _ = std::fs::remove_file(&old);
    let agent = ureq::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(6)).user_agent("IsaacSync").build();
    let Ok(rel) = agent.get("https://api.github.com/repos/bj4978693-sketch/isaac-sync/releases/latest").call().and_then(|r| Ok(r.into_json::<serde_json::Value>()?)) else { return false };
    let ver = |s: &str| s.trim_start_matches('v').split('.').map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    if ver(rel["tag_name"].as_str().unwrap_or("0")) <= ver(env!("CARGO_PKG_VERSION")) { return false; }
    let Some(url) = rel["assets"].as_array().into_iter().flatten().filter_map(|a| a["browser_download_url"].as_str()).find(|u| u.ends_with(".exe")) else { return false };
    status(format!("Updating to {}...", rel["tag_name"].as_str().unwrap_or("")));
    let mut bytes = vec![];
    if agent.get(url).call().map(|r| std::io::Read::read_to_end(&mut r.into_reader(), &mut bytes)).is_err() || bytes.len() < 100_000 { return false; }
    let tmp = exe.with_extension("exe.new");
    if std::fs::write(&tmp, &bytes).is_err() || std::fs::rename(&exe, &old).is_err() { return false; }
    if std::fs::rename(&tmp, &exe).is_err() { let _ = std::fs::rename(&old, &exe); return false; }
    std::process::Command::new(&exe).spawn().is_ok()
}

fn game_running() -> bool {
    hidden("tasklist", &["/FI", "IMAGENAME eq isaac-ng.exe", "/NH"]).output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains("isaac-ng.exe")).unwrap_or(false)
}

// ---------------------------------------------------------------- app state

#[derive(PartialEq, Clone, Copy)]
enum Page { Play, Sessions, Saves, Account }

#[derive(Default)]
struct Shared {
    status: String,
    busy: bool,
    error: String,
    logged_in: bool,
    sessions: Vec<Session>,
    exit: bool,
}

struct App {
    cfg: config::Config,
    page: Page,
    user: String,
    password: String,
    open_session: Option<usize>,
    shared: Arc<Mutex<Shared>>,
    demo: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        style(&cc.egui_ctx);
        let cfg = config::Config::load();
        let demo = std::env::var("ISAACSYNC_DEMO").is_ok();
        let app = App { user: cfg.user.clone(), cfg, page: Page::Play, password: String::new(), open_session: Some(0),
                        shared: Arc::new(Mutex::new(Shared::default())), demo };
        if demo {
            // ISAACSYNC_DEMO=play|sessions|account: example data, offline, for screenshots
            let mut app = app;
            app.page = match std::env::var("ISAACSYNC_DEMO").as_deref() { Ok("sessions") => Page::Sessions, Ok("saves") => Page::Saves, Ok("account") => Page::Account, _ => Page::Play };
            if app.cfg.user.is_empty() { app.cfg.user = "bj".into(); }
            app.fill_demo();
            return app;
        }
        // check for updates, then log back in with the saved password
        let (shared, ctx, cfg) = (app.shared.clone(), cc.egui_ctx.clone(), app.cfg.clone());
        std::thread::spawn(move || {
            let say = |s: String| { shared.lock().unwrap().status = s; ctx.request_repaint(); };
            if self_update(&say) { shared.lock().unwrap().exit = true; ctx.request_repaint(); return; }
            say(String::new());
            let pw = cfg.password();
            if cfg.user.is_empty() || pw.is_empty() { return; }
            let c = Client::new(&cfg.user);
            if c.login(&pw, false).is_ok() {
                let sessions = c.sessions().unwrap_or_default();
                let mut s = shared.lock().unwrap();
                s.logged_in = true;
                s.sessions = sessions;
            }
            ctx.request_repaint();
        });
        app
    }

    fn fill_demo(&self) {
        let mut s = self.shared.lock().unwrap();
        s.logged_in = true;
        let t = |h: i64| (chrono::Utc::now() - chrono::Duration::hours(h)).to_rfc3339();
        let slot = |n, items: &[u16], a, run| sync::SlotChange { slot: n, new_items: items.to_vec(), new_achievements: a, run_saved: run };
        s.sessions = vec![
            Session { time: t(2), pc: "2026-SL3ARM-104".into(), minutes: 41, slots: vec![slot(1, &[118, 182, 245, 331], 2, true)] },
            Session { time: t(26), pc: "DESKTOP-3SQL5TE".into(), minutes: 73, slots: vec![slot(1, &[1, 12, 114], 1, false), slot(3, &[4], 0, true)] },
            Session { time: t(50), pc: "DESKTOP-3SQL5TE".into(), minutes: 12, slots: vec![slot(1, &[], 0, false)] },
        ];
    }

    fn start(&self, ctx: &egui::Context, job: impl FnOnce(&dyn Fn(String)) -> Result<Vec<Session>, String> + Send + 'static) {
        let (shared, ctx) = (self.shared.clone(), ctx.clone());
        { let mut s = shared.lock().unwrap(); s.busy = true; s.error.clear(); }
        std::thread::spawn(move || {
            let say = |m: String| { shared.lock().unwrap().status = m; ctx.request_repaint(); };
            let result = job(&say);
            let mut s = shared.lock().unwrap();
            s.busy = false;
            match result {
                Ok(list) => { s.logged_in = true; s.sessions = list; }
                Err(e) => { s.error = e; s.status.clear(); }
            }
            ctx.request_repaint();
        });
    }

    fn login(&mut self, ctx: &egui::Context, create: bool) {
        self.cfg.user = self.user.trim().to_lowercase();
        self.cfg.set_password(&self.password);
        let (user, pw, cfg) = (self.cfg.user.clone(), self.password.clone(), self.cfg.clone());
        self.start(ctx, move |say| {
            say(if create { "Creating your account..." } else { "Logging in..." }.into());
            let c = Client::new(&user);
            c.login(&pw, create)?;
            cfg.save();
            say(String::new());
            c.sessions()
        });
    }

    fn play(&self, ctx: &egui::Context) {
        let cfg = self.cfg.clone();
        self.start(ctx, move |say| {
            if !std::path::Path::new(&cfg.game_exe).exists() { return Err("Choose where isaac-ng.exe is on the Account page first.".into()); }
            if game_running() { return Err("Isaac is already open. Close it, then press Play.".into()); }
            let mut c = Client::new(&cfg.user);
            c.skip = cfg.skip.clone();
            let last = c.sessions()?.into_iter().next();
            say(match &last {
                Some(s) => format!("Loading data from your session at {} ({})...", when(&s.time), s.pc),
                None => "No saved session yet - starting fresh.".into(),
            });
            c.download(say)?;
            std::thread::sleep(std::time::Duration::from_millis(1800));
            let before = sync::snapshot();
            let started = chrono::Utc::now();
            say("Playing - your progress uploads when you close Isaac.".into());
            let exe = std::path::Path::new(&cfg.game_exe);
            std::process::Command::new(exe).current_dir(exe.parent().unwrap()).spawn().map_err(|e| format!("Couldn't start Isaac: {e}"))?;
            std::thread::sleep(std::time::Duration::from_secs(6));
            // upload every 2 minutes while playing, so a crash or power cut loses at most that much
            let mut last_upload = std::time::Instant::now();
            while game_running() {
                std::thread::sleep(std::time::Duration::from_secs(2));
                if last_upload.elapsed().as_secs() >= 120 {
                    last_upload = std::time::Instant::now();
                    if c.upload(&|_| {}).map(|n| n > 0).unwrap_or(false) {
                        say(format!("Playing - progress saved at {}", chrono::Local::now().format("%-I:%M %p")));
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(1500)); // let Isaac finish writing
            c.upload(say)?;
            let session = Session {
                time: started.to_rfc3339(),
                pc: sync::pc_name(),
                minutes: ((chrono::Utc::now() - started).num_seconds() / 60) as u32,
                slots: sync::changes(&before, &sync::snapshot()),
            };
            c.add_session(session)?;
            say("Saved to your account.".into());
            c.sessions()
        });
    }
}

/// "2:41 PM, 30 Nov"
fn when(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339).map(|t| t.with_timezone(&chrono::Local).format("%-I:%M %p, %-d %b").to_string()).unwrap_or_default()
}

// ---------------------------------------------------------------- look

fn style(ctx: &egui::Context) {
    ctx.style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 8.0);
        s.spacing.button_padding = Vec2::new(14.0, 7.0);
        s.visuals.widgets.inactive.rounding = Rounding::same(8.0);
        s.visuals.widgets.hovered.rounding = Rounding::same(8.0);
        s.visuals.widgets.active.rounding = Rounding::same(8.0);
        s.visuals.selection.bg_fill = ACCENT;
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Heading, FontId::proportional(24.0));
    });
}

struct Pal { window: Color32, sidebar: Color32, card: Color32, line: Color32, text: Color32, sub: Color32 }

fn pal(dark: bool) -> Pal {
    if dark {
        Pal { window: Color32::from_rgb(30, 30, 32), sidebar: Color32::from_rgba_unmultiplied(44, 44, 48, 245), card: Color32::from_rgb(44, 44, 46),
              line: Color32::from_rgb(58, 58, 60), text: Color32::from_rgb(245, 245, 247), sub: Color32::from_rgb(152, 152, 157) }
    } else {
        Pal { window: Color32::from_rgb(255, 255, 255), sidebar: Color32::from_rgba_unmultiplied(236, 236, 240, 245), card: Color32::from_rgb(246, 246, 248),
              line: Color32::from_rgb(226, 226, 230), text: Color32::from_rgb(29, 29, 31), sub: Color32::from_rgb(110, 110, 115) }
    }
}

fn card(ui: &mut egui::Ui, p: &Pal, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::none().fill(p.card).stroke(Stroke::new(1.0, p.line)).rounding(12.0).inner_margin(16.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

fn pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::none().fill(color.gamma_multiply(0.16)).rounding(10.0).inner_margin(egui::Margin::symmetric(8.0, 3.0))
        .show(ui, |ui| { ui.label(RichText::new(text).color(color).size(12.0)); });
}

/// macOS-style toggle; true when flipped this frame
fn switch(ui: &mut egui::Ui, on: &mut bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(40.0, 24.0), Sense::click());
    if resp.clicked() { *on = !*on; }
    let t = ui.ctx().animate_bool(resp.id, *on);
    let off = if ui.visuals().dark_mode { Color32::from_rgb(72, 72, 74) } else { Color32::from_rgb(220, 220, 224) };
    ui.painter().rect_filled(r, 12.0, Color32::from_rgb(48, 209, 88).lerp_to_gamma(off, 1.0 - t));
    let x = egui::lerp(r.left() + 12.0..=r.right() - 12.0, t);
    ui.painter().circle_filled(egui::pos2(x, r.center().y), 10.0, Color32::WHITE);
    resp.clicked()
}

fn big_button(ui: &mut egui::Ui, text: &str, fill: Color32, enabled: bool) -> bool {
    let b = egui::Button::new(RichText::new(text).color(Color32::WHITE).size(15.0).strong()).fill(fill).rounding(10.0).min_size(Vec2::new(ui.available_width(), 40.0));
    ui.add_enabled(enabled, b).clicked()
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] { [0.0; 4] }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.shared.lock().unwrap().exit { ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
        let dark = ctx.style().visuals.dark_mode;
        let p = pal(dark);
        let logged_in = self.shared.lock().unwrap().logged_in;
        egui::CentralPanel::default().frame(egui::Frame::none().fill(p.window).rounding(12.0).stroke(Stroke::new(1.0, p.line)))
            .show(ctx, |ui| {
                let full = ui.max_rect();
                // sidebar background (logged in only), drawn first so content sits on top
                if logged_in {
                    let side = egui::Rect::from_min_size(full.min, Vec2::new(210.0, full.height()));
                    ui.painter().rect_filled(side, Rounding { nw: 12.0, sw: 12.0, ne: 0.0, se: 0.0 }, p.sidebar);
                    ui.painter().vline(side.right(), side.y_range(), Stroke::new(1.0, p.line));
                }
                self.title_bar(ui, ctx, &p, full);
                if logged_in { self.main_ui(ui, ctx, &p, full); } else { self.login_ui(ui, ctx, &p, full); }
            });
    }
}

impl App {
    fn title_bar(&self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Pal, full: egui::Rect) {
        let bar = egui::Rect::from_min_size(full.min, Vec2::new(full.width(), 38.0));
        let drag = ui.interact(bar, ui.id().with("drag"), Sense::click_and_drag());
        if drag.drag_started() { ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag); }
        if drag.double_clicked() { ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!ctx.input(|i| i.viewport().maximized.unwrap_or(false)))); }
        let lights = [(Color32::from_rgb(255, 95, 87), "x"), (Color32::from_rgb(254, 188, 46), "-"), (Color32::from_rgb(40, 200, 64), "+")];
        let group = egui::Rect::from_min_size(full.min + Vec2::new(14.0, 13.0), Vec2::new(56.0, 12.0));
        let hover_group = ui.rect_contains_pointer(group.expand(4.0));
        for (i, (c, sym)) in lights.iter().enumerate() {
            let center = full.min + Vec2::new(20.0 + i as f32 * 20.0, 19.0);
            let r = ui.interact(egui::Rect::from_center_size(center, Vec2::splat(13.0)), ui.id().with(i), Sense::click());
            ui.painter().circle(center, 6.0, *c, Stroke::new(0.5, c.gamma_multiply(0.7)));
            if hover_group { ui.painter().text(center, egui::Align2::CENTER_CENTER, *sym, FontId::monospace(10.0), Color32::from_black_alpha(150)); }
            if r.clicked() {
                ctx.send_viewport_cmd(match i {
                    0 => egui::ViewportCommand::Close,
                    1 => egui::ViewportCommand::Minimized(true),
                    _ => egui::ViewportCommand::Maximized(!ctx.input(|i| i.viewport().maximized.unwrap_or(false))),
                });
            }
        }
        ui.painter().text(egui::pos2(full.center().x, full.min.y + 19.0), egui::Align2::CENTER_CENTER, "Isaac Sync", FontId::proportional(13.0), p.sub);
    }

    fn login_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Pal, full: egui::Rect) {
        let (busy, status, error) = { let s = self.shared.lock().unwrap(); (s.busy, s.status.clone(), s.error.clone()) };
        let area = egui::Rect::from_center_size(full.center() + Vec2::new(0.0, 14.0), Vec2::new(340.0, 400.0));
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(area), |ui| {
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                ui.painter().rect_filled(r, 16.0, ACCENT);
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "⟳", FontId::proportional(34.0), Color32::WHITE);
                ui.add_space(6.0);
                ui.label(RichText::new("Isaac Sync").size(24.0).strong().color(p.text));
                ui.label(RichText::new("Your Isaac progress on every PC").color(p.sub));
                ui.add_space(14.0);
                let field = |ui: &mut egui::Ui, v: &mut String, hint: &str, pw: bool| {
                    ui.add(egui::TextEdit::singleline(v).hint_text(hint).password(pw).desired_width(f32::INFINITY).margin(Vec2::new(10.0, 8.0)))
                };
                field(ui, &mut self.user, "Username", false);
                let pw = field(ui, &mut self.password, "Password", true);
                ui.add_space(6.0);
                let enter = pw.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if big_button(ui, "Log in", ACCENT, !busy) || (enter && !busy) { self.login(ctx, false); }
                if ui.add_enabled(!busy, egui::Button::new("Create account").frame(false)).clicked() { self.login(ctx, true); }
                ui.add_space(8.0);
                if busy { ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new(&status).color(p.sub)); }); }
                else if !error.is_empty() { ui.label(RichText::new(&error).color(Color32::from_rgb(255, 69, 58))); }
                else if !status.is_empty() { ui.label(RichText::new(&status).color(p.sub)); }
            });
        });
    }

    fn main_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Pal, full: egui::Rect) {
        // sidebar
        let side = egui::Rect::from_min_max(full.min + Vec2::new(10.0, 50.0), egui::pos2(full.min.x + 200.0, full.max.y - 10.0));
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(side), |ui| {
            ui.label(RichText::new(self.cfg.user.to_uppercase()).size(11.0).color(p.sub));
            for (page, icon, name) in [(Page::Play, "▶", "Play"), (Page::Sessions, "🕘", "Sessions"), (Page::Saves, "💾", "Save files"), (Page::Account, "👤", "Account")] {
                let sel = self.page == page;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
                if sel { ui.painter().rect_filled(r, 7.0, ACCENT); } else if resp.hovered() { ui.painter().rect_filled(r, 7.0, p.line); }
                let c = if sel { Color32::WHITE } else { p.text };
                ui.painter().text(r.left_center() + Vec2::new(12.0, 0.0), egui::Align2::LEFT_CENTER, icon, FontId::proportional(14.0), if sel { c } else { ACCENT });
                ui.painter().text(r.left_center() + Vec2::new(36.0, 0.0), egui::Align2::LEFT_CENTER, name, FontId::proportional(14.0), c);
                if resp.clicked() { self.page = page; }
            }
        });
        // content
        let content = egui::Rect::from_min_max(egui::pos2(full.min.x + 234.0, full.min.y + 46.0), full.max - Vec2::new(24.0, 18.0));
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(content), |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match self.page {
                Page::Play => self.play_page(ui, ctx, p),
                Page::Sessions => self.sessions_page(ui, p),
                Page::Saves => self.saves_page(ui, p),
                Page::Account => self.account_page(ui, p),
            });
        });
    }

    fn play_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Pal) {
        let (busy, status, error, last) = { let s = self.shared.lock().unwrap(); (s.busy, s.status.clone(), s.error.clone(), s.sessions.first().cloned()) };
        ui.label(RichText::new("Play").size(26.0).strong().color(p.text));
        ui.label(RichText::new("Syncs your saves, opens Isaac, and uploads your progress when you close it.").color(p.sub));
        ui.add_space(8.0);
        card(ui, p, |ui| {
            ui.label(RichText::new("LAST SESSION").size(11.0).color(p.sub));
            match &last {
                Some(s) => {
                    ui.label(RichText::new(when(&s.time)).size(22.0).strong().color(p.text));
                    ui.horizontal_wrapped(|ui| {
                        pill(ui, &s.pc, ACCENT);
                        pill(ui, &format!("{} min", s.minutes), p.sub);
                        let items: usize = s.slots.iter().map(|c| c.new_items.len()).sum();
                        let ach: u32 = s.slots.iter().map(|c| c.new_achievements).sum();
                        if items > 0 { pill(ui, &format!("+{items} items"), Color32::from_rgb(48, 209, 88)); }
                        if ach > 0 { pill(ui, &format!("+{ach} achievements"), Color32::from_rgb(255, 159, 10)); }
                        for c in s.slots.iter().filter(|c| c.run_saved) { pill(ui, &format!("Slot {} run in progress", c.slot), Color32::from_rgb(191, 90, 242)); }
                    });
                    let names: Vec<String> = s.slots.iter().flat_map(|c| c.new_items.iter().map(|&i| sync::item_name(i))).collect();
                    if !names.is_empty() { ui.label(RichText::new(names.join(" · ")).color(p.sub)); }
                }
                None => { ui.label(RichText::new("No sessions yet").size(18.0).color(p.text)); }
            }
        });
        ui.add_space(10.0);
        if big_button(ui, if busy { "Playing..." } else { "▶  Play Isaac" }, Color32::from_rgb(48, 176, 86), !busy && !self.demo) { self.play(ctx); }
        ui.add_space(6.0);
        if busy || !status.is_empty() { ui.horizontal(|ui| { if busy { ui.spinner(); } ui.label(RichText::new(&status).color(p.sub)); }); }
        if !error.is_empty() { ui.label(RichText::new(&error).color(Color32::from_rgb(255, 69, 58))); }
    }

    fn sessions_page(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let sessions = self.shared.lock().unwrap().sessions.clone();
        ui.label(RichText::new("Sessions").size(26.0).strong().color(p.text));
        ui.label(RichText::new("Every time you played, on any PC, and what you found.").color(p.sub));
        ui.add_space(8.0);
        if sessions.is_empty() { ui.label(RichText::new("Nothing yet. Press Play to start your first session.").color(p.sub)); }
        for (i, s) in sessions.iter().enumerate() {
            let open = self.open_session == Some(i);
            let resp = egui::Frame::none().fill(p.card).stroke(Stroke::new(1.0, if open { ACCENT } else { p.line })).rounding(12.0).inner_margin(14.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(when(&s.time)).size(16.0).strong().color(p.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            // drawn, not a font glyph: the built-in font has no down-pointing triangle
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                            let c = r.center();
                            let pts = if open { vec![c + Vec2::new(-4.0, -2.0), c + Vec2::new(4.0, -2.0), c + Vec2::new(0.0, 3.0)] }
                                      else { vec![c + Vec2::new(-2.0, -4.0), c + Vec2::new(3.0, 0.0), c + Vec2::new(-2.0, 4.0)] };
                            ui.painter().add(egui::Shape::convex_polygon(pts, p.sub, Stroke::NONE));
                            ui.label(RichText::new(format!("{} min", s.minutes)).color(p.sub));
                        });
                    });
                    ui.horizontal_wrapped(|ui| {
                        pill(ui, &s.pc, ACCENT);
                        for c in &s.slots {
                            let mut t = format!("Slot {}", c.slot);
                            if !c.new_items.is_empty() { t += &format!(" · +{} items", c.new_items.len()); }
                            if c.new_achievements > 0 { t += &format!(" · +{} 🏆", c.new_achievements); }
                            if c.run_saved { t += " · run in progress"; }
                            pill(ui, &t, p.sub);
                        }
                    });
                    if open {
                        for c in s.slots.iter().filter(|c| !c.new_items.is_empty()) {
                            ui.add_space(4.0);
                            ui.label(RichText::new(format!("FOUND IN SLOT {}", c.slot)).size(11.0).color(p.sub));
                            ui.horizontal_wrapped(|ui| for &id in &c.new_items { pill(ui, &sync::item_name(id), Color32::from_rgb(48, 176, 86)); });
                        }
                    }
                }).response.interact(Sense::click());
            if resp.clicked() { self.open_session = if open { None } else { Some(i) }; }
            ui.add_space(2.0);
        }
    }

    fn saves_page(&mut self, ui: &mut egui::Ui, p: &Pal) {
        ui.label(RichText::new("Save files").size(26.0).strong().color(p.text));
        ui.label(RichText::new("Choose what syncs for each save slot on this PC. Off means this PC keeps its own copy.").color(p.sub));
        ui.add_space(8.0);
        for slot in 1..=3 {
            card(ui, p, |ui| {
                ui.label(RichText::new(format!("Save file {slot}")).size(17.0).strong().color(p.text));
                ui.add_space(4.0);
                for (part, name, what) in [("progress", "Progress", "Achievements, items found, stats and unlocks"),
                                           ("run", "Run in progress", "The run you can continue from the menu")] {
                    let key = format!("{part}{slot}");
                    let mut on = !self.cfg.skip.contains(&key);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(name).color(p.text));
                            ui.label(RichText::new(what).size(12.0).color(p.sub));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if switch(ui, &mut on) {
                                self.cfg.skip.retain(|k| *k != key);
                                if !on { self.cfg.skip.push(key.clone()); }
                                self.cfg.save();
                            }
                        });
                    });
                }
            });
            ui.add_space(6.0);
        }
    }

    fn account_page(&mut self, ui: &mut egui::Ui, p: &Pal) {
        ui.label(RichText::new("Account").size(26.0).strong().color(p.text));
        ui.add_space(8.0);
        card(ui, p, |ui| {
            ui.label(RichText::new("SIGNED IN AS").size(11.0).color(p.sub));
            ui.label(RichText::new(&self.cfg.user).size(18.0).strong().color(p.text));
        });
        ui.add_space(8.0);
        card(ui, p, |ui| {
            ui.label(RichText::new("GAME").size(11.0).color(p.sub));
            ui.label(RichText::new(if self.cfg.game_exe.is_empty() { "Not set - choose isaac-ng.exe" } else { &self.cfg.game_exe }).color(p.text));
            if ui.button("Choose isaac-ng.exe...").clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("Isaac", &["exe"]).set_title("Find isaac-ng.exe").pick_file() {
                    self.cfg.game_exe = f.display().to_string();
                    self.cfg.save();
                }
            }
        });
        ui.add_space(8.0);
        card(ui, p, |ui| {
            ui.label(RichText::new(format!("Isaac Sync {}", env!("CARGO_PKG_VERSION"))).color(p.sub));
            if ui.button("Log out").clicked() {
                self.cfg.password_protected.clear();
                self.cfg.save();
                self.password.clear();
                let mut s = self.shared.lock().unwrap();
                s.logged_in = false;
                s.sessions.clear();
            }
        });
    }
}
