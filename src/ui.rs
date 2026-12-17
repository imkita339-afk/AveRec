use super::*;
use eframe::egui::*;
use Color32 as C;
const INK: C = C::from_rgb(28, 32, 55);
const BG: C = C::from_rgb(242, 244, 251);
const MUTED: C = C::from_rgb(92, 102, 132);
const VIOLET: C = C::from_rgb(100, 77, 222);
const MINT: C = C::from_rgb(89, 227, 191);
const WHITE: C = C::WHITE;
fn label(s: impl Into<String>, size: f32, c: C) -> RichText {
    RichText::new(s).size(size).color(c)
}
fn btn(s: &str, w: f32, h: f32, bg: C, c: C) -> Button<'static> {
    Button::new(label(s, 15., c))
        .fill(bg)
        .stroke(Stroke::NONE)
        .corner_radius(10)
        .min_size(vec2(w, h))
}
fn card(bg: C) -> Frame {
    Frame::new().fill(bg).inner_margin(20).corner_radius(18)
}
fn logo(p: &Painter, rect: Rect) {
    p.rect_filled(rect, rect.width() * 0.3, VIOLET);
    for (i, h) in [0.2, 0.44, 0.67, 0.34, 0.18].into_iter().enumerate() {
        let v = vec2(0., rect.height() * h * 0.5);
        let center = rect.center() + vec2((i as f32 - 2.) * rect.width() * 0.14, 0.);
        p.line_segment(
            [center - v, center + v],
            Stroke::new(rect.width() * 0.075, if i == 3 { MINT } else { WHITE }),
        );
    }
}
#[derive(PartialEq, Clone, Copy)]
enum State {
    Idle,
    Download,
    Loading,
    Live,
    Stopping,
    Processing,
    Export,
    Updating,
}
struct App {
    state: State,
    devices: Vec<(u32, String)>,
    device: usize,
    model: usize,
    fast: bool,
    deferred: bool,
    threshold: f32,
    rx: mpsc::Receiver<Event>,
    tx: Sender<Event>,
    stop: Arc<AtomicBool>,
    lines: Vec<Line>,
    participants: usize,
    draft: String,
    notice: String,
    status: String,
    sec: usize,
    wave: [f32; 72],
    close: bool,
    preview: bool,
    update_visible: bool,
    update_plan: Option<update::Plan>,
    update_message: String,
    selection: Option<export::Selection>,
    last: Option<PathBuf>,
    exported: Option<Vec<PathBuf>>,
    font_size: f32,
    copied_until: f64,
}
impl App {
    fn new(ctx: &Context) -> Self {
        let mut fonts = FontDefinitions::default();
        if let Ok(data) = fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
            fonts
                .font_data
                .insert("segoe".into(), FontData::from_owned(data).into());
            fonts
                .families
                .get_mut(&FontFamily::Proportional)
                .unwrap()
                .insert(0, "segoe".into());
        }
        ctx.set_fonts(fonts);
        let mut v = Visuals::light();
        v.widgets.inactive.bg_fill = BG;
        v.widgets.inactive.weak_bg_fill = BG;
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.selection.bg_fill = VIOLET;
        ctx.set_theme(ThemePreference::Light);
        ctx.all_styles_mut(|s| {
            s.visuals = v.clone();
            s.spacing.item_spacing = vec2(10., 8.);
            s.spacing.interact_size.y = 34.;
            s.spacing.button_padding = vec2(12., 5.);
            s.text_styles
                .insert(TextStyle::Button, FontId::proportional(15.));
        });
        let (tx, rx) = mpsc::channel();
        Self {
            state: State::Idle,
            devices: audio::devices(),
            device: 0,
            fast: fs::read_to_string(root().join("fast")).as_deref().ok() != Some("0"),
            deferred: fs::read_to_string(root().join("timing")).as_deref().ok() == Some("after"),
            model: fs::read_to_string(root().join("model"))
                .ok()
                .and_then(|s| s.parse().ok())
                .filter(|&i| i <= 3)
                .unwrap_or(0),
            threshold: 0.55,
            tx,
            rx,
            stop: Arc::new(false.into()),
            lines: vec![],
            participants: 0,
            draft: String::new(),
            notice: String::new(),
            status: String::new(),
            sec: 0,
            wave: [0.; 72],
            close: false,
            font_size: fs::read_to_string(root().join("font-size"))
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
                .filter(|v| (14.0..=30.0).contains(v))
                .unwrap_or(18.),
            copied_until: 0.,
            selection: None,
            last: None,
            exported: None,
            update_visible: false,
            update_plan: None,
            update_message: String::new(),
            preview: std::env::args().nth(1).as_deref() == Some("--preview"),
        }
    }
    fn missing(&self) -> u64 {
        if self.model == SPK {
            return 0;
        }
        [self.model, SPK]
            .into_iter()
            .filter(|&i| !installed(i))
            .map(|i| MODELS[i].3)
            .sum()
    }
    fn begin(&mut self, download_only: bool) {
        self.begin_with_zip(download_only, None)
    }
    fn begin_with_zip(&mut self, download_only: bool, zip: Option<(usize, PathBuf)>) {
        self.notice.clear();
        self.exported = None;
        self.status.clear();
        self.stop = Arc::new(false.into());
        let stop = self.stop.clone();
        let tx = self.tx.clone();
        let id = self.model;
        let d = self.devices[self.device].0;
        let th = self.threshold;
        let fast = self.fast;
        let deferred = self.deferred;
        self.state = if download_only {
            State::Download
        } else {
            State::Loading
        };
        let _ = fs::write(root().join("model"), id.to_string());
        thread::spawn(move || {
            let result = if let Some((i, path)) = zip {
                models::install_zip(i, &path, &tx, &stop).and_then(|_| {
                    let speaker = path.with_file_name(format!("{}.zip", MODELS[SPK].0));
                    if !installed(SPK) && speaker.is_file() {
                        models::install_zip(SPK, &speaker, &tx, &stop)?;
                    }
                    Ok(())
                })
            } else if download_only {
                download(SPK, &tx, &stop).and_then(|_| download(id, &tx, &stop))
            } else {
                audio::run(
                    d,
                    (id != SPK).then_some(id),
                    fast,
                    deferred,
                    th,
                    tx.clone(),
                    stop,
                    None,
                )
            };
            let _ = tx.send(Event::Done(result.map_err(|e| e.to_string())));
        });
    }
    fn consume(&mut self, ctx: &Context) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Event::Exported(r) => {
                    self.state = State::Idle;
                    match r {
                        Ok(files) => self.exported = Some(files),
                        Err(e) => self.notice = e,
                    }
                    if self.close {
                        ctx.send_viewport_cmd(ViewportCommand::Close)
                    }
                }
                Event::Checked(result) => {
                    self.state = State::Idle;
                    match result {
                        Ok(Some(plan)) => {
                            self.update_message = format!("Доступна версия {}", plan.version);
                            self.update_plan = Some(plan);
                        }
                        Ok(None) => self.update_message = "У вас последняя версия AveRec.".into(),
                        Err(msg) => self.update_message = msg,
                    }
                    if self.stop.load(Ordering::Relaxed) {
                        self.update_visible = false
                    }
                    if self.close {
                        ctx.send_viewport_cmd(ViewportCommand::Close)
                    }
                }
                Event::Updated(result) => {
                    self.state = State::Idle;
                    if let Err(e) = result {
                        self.update_message = e;
                    } else {
                        self.close = true
                    }
                    if self.close {
                        ctx.send_viewport_cmd(ViewportCommand::Close)
                    }
                }
                Event::Started(path) => {
                    self.last = Some(path);
                    self.lines.clear();
                    self.participants = 0;
                    self.draft.clear();
                    self.wave.fill(0.);
                    self.sec = 0;
                    if !self.stop.load(Ordering::Relaxed) {
                        self.state = State::Live
                    }
                }
                Event::Draft(t) => self.draft = t,
                Event::Line(l) => {
                    self.draft.clear();
                    self.participants = self.participants.max(l.who.unwrap_or(0));
                    self.lines.push(l)
                }
                Event::Level(s, p) => {
                    self.sec = s;
                    self.wave.rotate_left(1);
                    self.wave[71] = p.sqrt()
                }
                Event::Notice(t) => self.notice = t,
                Event::Progress(t) if self.state == State::Updating => self.update_message = t,
                Event::Progress(t) => self.status = t,
                Event::Finishing => self.state = State::Stopping,
                Event::Processing(progress) => {
                    self.state = State::Processing;
                    self.status = if self.stop.load(Ordering::Relaxed) {
                        "Отмена…".into()
                    } else {
                        progress
                            .map(|n| format!("Расшифровка · {n}%"))
                            .unwrap_or_else(|| "Загрузка модели…".into())
                    };
                }
                Event::Done(r) => {
                    self.status = if self.stop.load(Ordering::Relaxed)
                        && !self.close
                        && self.state == State::Stopping
                        && self.sec == 0
                    {
                        ""
                    } else if self.state == State::Download {
                        "Модель готова"
                    } else if self.state == State::Processing {
                        if self.lines.is_empty() {
                            "Сохранено аудио"
                        } else {
                            "Запись сохранена"
                        }
                    } else if self.state == State::Stopping {
                        "Запись сохранена"
                    } else {
                        ""
                    }
                    .into();
                    if let Err(e) = r {
                        self.notice = e;
                        self.status.clear()
                    }
                    self.state = State::Idle;
                    if self.close {
                        ctx.send_viewport_cmd(ViewportCommand::Close)
                    }
                }
            }
        }
        if self.state != State::Idle {
            let interval = if self.state == State::Live { 100 } else { 250 };
            ctx.request_repaint_after(Duration::from_millis(interval));
            if ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.close = true;
                if self.state != State::Processing {
                    self.stop.store(true, Ordering::Relaxed)
                }
            }
        }
    }
    fn action(&mut self) {
        match self.state {
            State::Idle => self.begin(self.missing() > 0),
            State::Stopping | State::Export | State::Updating => {}
            State::Processing => {
                self.stop.store(true, Ordering::Relaxed);
                self.status = "Отмена…".into();
            }
            _ => {
                self.stop.store(true, Ordering::Relaxed);
                if self.state != State::Download {
                    self.state = State::Stopping
                }
            }
        }
    }
    fn timer(&mut self, ui: &mut Ui) {
        let missing = self.missing();
        let live = self.state == State::Live;
        let idle = self.state == State::Idle;
        let state = match self.state {
            State::Idle if missing > 0 => "Нужна модель",
            State::Idle if !self.status.is_empty() => &self.status,
            State::Idle => "Готово к записи",
            State::Live => "Идёт запись",
            State::Processing => &self.status,
            State::Loading if self.deferred || self.model == SPK => "Запуск записи…",
            State::Updating => "Обновление…",
            State::Loading => "Запуск модели…",
            State::Stopping | State::Export => "Сохранение…",
            State::Download if self.status.is_empty() => "Загрузка…",
            State::Download => &self.status,
        };
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 150.), Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, 22, INK);
        let y = r.center().y;
        let x = r.left() + 30.;
        let accent = if live {
            C::from_rgb(255, 123, 136)
        } else {
            MINT
        };
        p.circle_filled(pos2(x + 5., y - 31.), 4.5, accent);
        p.text(
            pos2(x + 20., y - 31.),
            Align2::LEFT_CENTER,
            state,
            FontId::proportional(15.),
            accent,
        );
        p.text(
            pos2(x - 2., y + 14.),
            Align2::LEFT_CENTER,
            clock(self.sec),
            FontId::monospace(39.),
            WHITE,
        );
        let start = x + 224.;
        let end = r.right() - 244.;
        for i in 0..72 {
            let t = i as f32 / 71.;
            let bx = start + (end - start) * t;
            let peak = if live || self.sec > 0 {
                self.wave[i]
            } else {
                let envelope = |center: f32, width: f32| (-((t - center) / width).powi(2)).exp();
                (0.12 + 0.88 * (i as f32 * 1.155).sin().abs())
                    * (0.39 * envelope(0.18, 0.07)
                        + 0.87 * envelope(0.39, 0.095)
                        + 0.67 * envelope(0.62, 0.074)
                        + 0.43 * envelope(0.82, 0.054))
            };
            let h = 2. + peak * 48.;
            let col = if live {
                MINT
            } else {
                C::from_rgb(
                    160 - (68. * t) as u8,
                    134 + (91. * t) as u8,
                    255 - (39. * t) as u8,
                )
            };
            let w = ((end - start) / 110.).clamp(2., 5.);
            p.rect_filled(Rect::from_center_size(pos2(bx, y), vec2(w, h * 2.)), 3, col);
        }
        let title = match self.state {
            State::Idle
                if missing > 0
                    && [SPK, self.model]
                        .into_iter()
                        .any(|i| !installed(i) && models::local_archive(i).is_file()) =>
            {
                "Установить".into()
            }
            State::Idle if missing > 0 => format!("Скачать · {} МБ", missing.div_ceil(1000000)),
            State::Idle => "Начать запись".into(),
            State::Live => "Остановить".into(),
            State::Processing => "Отменить текст".into(),
            State::Stopping | State::Export => "Сохранение…".into(),
            _ => "Отменить".into(),
        };
        let center = pos2(r.right() - 122., y - 9.);
        let b = Rect::from_center_size(center, vec2(188., 54.));
        let resp = ui
            .interact(b, ui.id().with("record"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let p = ui.painter();
        p.rect_filled(
            b,
            16,
            if resp.hovered() {
                accent.gamma_multiply(0.92)
            } else {
                accent
            },
        );
        let symbol = live || (idle && missing == 0);
        if symbol {
            let a = pos2(b.left() + 28., center.y);
            if live {
                p.rect_filled(Rect::from_center_size(a, vec2(14., 14.)), 3, INK);
            } else {
                p.circle_stroke(a, 9., Stroke::new(1.7, INK));
                p.circle_filled(a, 5., INK);
            }
        }
        p.text(
            center + vec2(if symbol { 10. } else { 0. }, 0.),
            Align2::CENTER_CENTER,
            title,
            FontId::proportional(17.),
            INK,
        );
        if symbol {
            p.text(
                center + vec2(0., 47.),
                Align2::CENTER_CENTER,
                "Ctrl + R",
                FontId::proportional(13.),
                C::from_rgb(185, 192, 220),
            );
        }
        if self.selection.is_none() && !self.update_visible && resp.clicked()
            || (self.selection.is_none()
                && !self.update_visible
                && symbol
                && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::R)))
        {
            self.action()
        }
    }
    fn check_updates(&mut self) {
        self.update_visible = true;
        self.update_plan = None;
        self.update_message = "Проверяю версию на GitHub…".into();
        self.state = State::Updating;
        self.stop = Arc::new(false.into());
        let stop = self.stop.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = std::env::current_exe()
                .map_err(|e| e.to_string())
                .and_then(|path| {
                    update::check(&path, Some(env!("CARGO_PKG_VERSION")), &stop)
                        .map_err(|e| e.to_string())
                });
            let _ = tx.send(Event::Checked(result));
        });
    }
    fn update_dialog(&mut self, ctx: &Context) {
        if !self.update_visible {
            return;
        }
        let mut start = false;
        let mut dismiss = false;
        let busy = self.state == State::Updating;
        let dialog = Modal::new(Id::new("app-update"))
            .frame(card(WHITE))
            .show(ctx, |ui| {
                ui.set_width(408.);
                ui.label(label("Обновление AveRec", 22., INK).strong());
                ui.label(label(
                    format!("Установлена версия {}", env!("CARGO_PKG_VERSION")),
                    14.,
                    MUTED,
                ));
                ui.separator();
                ui.label(label(&self.update_message, 16., INK));
                if let Some(plan) = &self.update_plan {
                    let desc = if plan.partial {
                        "Изменённые фрагменты"
                    } else {
                        "Обновлённый файл приложения"
                    };
                    ui.label(label(
                        format!("{desc} · {:.2} МБ", plan.bytes as f32 / 1e6),
                        15.,
                        VIOLET,
                    ));
                    ui.label(label(
                        "Программа перезапустится. Модели и записи останутся на компьютере.",
                        14.,
                        MUTED,
                    ));
                }
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    dismiss = ui
                        .add(btn(
                            if busy {
                                "Отменить"
                            } else {
                                "Закрыть"
                            },
                            119.,
                            40.,
                            BG,
                            INK,
                        ))
                        .clicked();
                    if self.update_plan.is_some() {
                        start = ui
                            .add(btn("Обновить и перезапустить", 270., 40., VIOLET, WHITE))
                            .clicked();
                    }
                });
            });
        if dismiss || dialog.should_close() {
            if busy {
                self.stop.store(true, Ordering::Relaxed)
            } else {
                self.update_visible = false;
                self.update_plan = None;
            }
        } else if start {
            let plan = self.update_plan.take().unwrap();
            self.state = State::Updating;
            self.update_message = "Загрузка…".into();
            let tx = self.tx.clone();
            let stop = self.stop.clone();
            thread::spawn(move || {
                let result = std::env::current_exe()
                    .map_err(|e| e.to_string())
                    .and_then(|path| {
                        update::install(&path, &plan, &stop, |n| {
                            let _ = tx.send(Event::Progress(format!(
                                "Загружено {}%   ·   {:.2} МБ",
                                n * 100 / plan.bytes,
                                plan.bytes as f32 / 1e6
                            )));
                        })
                        .map_err(|e| e.to_string())
                    });
                let _ = tx.send(Event::Updated(result));
            });
        }
    }

    fn save_dialog(&mut self, ctx: &Context) {
        let Some(selection) = self.selection.as_mut() else {
            return;
        };
        let mut cancel = false;
        let mut save = false;
        let dialog = Modal::new(Id::new("save-dialog"))
            .frame(card(WHITE))
            .show(ctx, |ui| {
                ui.set_width(405.);
                ui.label(label("Сохранить как…", 23., INK).strong());
                ui.label(label("Запись по дате и времени", 14., MUTED));
                let display = |p: &std::path::Path| {
                    p.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                };
                ComboBox::from_id_salt("saved-files")
                    .width(ui.available_width())
                    .truncate()
                    .selected_text(display(selection.source()))
                    .show_ui(ui, |ui| {
                        for (i, p) in selection.files.iter().enumerate() {
                            if ui
                                .selectable_value(&mut selection.index, i, display(p))
                                .changed()
                            {
                                selection.sound = true;
                                selection.text = p.with_extension("txt").is_file();
                            }
                        }
                    });
                ui.add_space(4.);
                ui.checkbox(&mut selection.sound, label("Аудиозапись · WAV", 16., INK));
                let has_txt = selection.source().with_extension("txt").is_file();
                if !has_txt {
                    selection.text = false;
                }
                ui.add_enabled(
                    has_txt,
                    Checkbox::new(
                        &mut selection.text,
                        label("Расшифровка с участниками · TXT", 16., INK),
                    ),
                );
                ui.label(label(
                    if !has_txt {
                        "Для этой записи нет сохранённой расшифровки."
                    } else if selection.sound && selection.text {
                        "Оба файла получат одно имя и разные расширения."
                    } else {
                        "Исходная запись останется в «Моих записях»."
                    },
                    14.,
                    MUTED,
                ));
                ui.add_space(8.);
                ui.horizontal(|ui| {
                    cancel = ui.add(btn("Отмена", 122., 42., BG, INK)).clicked();
                    save = ui
                        .add_enabled(
                            selection.sound || selection.text,
                            btn("Выбрать имя и папку…", 270., 42., VIOLET, WHITE),
                        )
                        .clicked();
                });
            });
        if cancel || dialog.should_close() {
            self.selection = None;
            return;
        }
        if save {
            match selection.choose() {
                Ok(Some(dest)) => {
                    let source = self.selection.take().unwrap();
                    let tx = self.tx.clone();
                    self.state = State::Export;
                    self.exported = None;
                    thread::spawn(move || {
                        let _ = tx.send(Event::Exported(
                            source.save(dest).map_err(|e| e.to_string()),
                        ));
                    });
                }
                Ok(None) => {}
                Err(e) => {
                    self.notice = e.to_string();
                    self.selection = None;
                }
            }
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        let h = ui.available_height();
        card(WHITE).show(ui,|ui|{
            ui.set_min_size(vec2(ui.available_width(),h-40.));
            ui.horizontal(|ui|{ui.set_min_height(34.);ui.label(label("Параметры",21.,INK).strong());});

            ui.separator();
            ui.add_enabled_ui(self.state==State::Idle,|ui|{
                let width=ui.available_width();
                ui.spacing_mut().interact_size.y=41.;
                ui.add_space(6.);
                ui.label(label("Микрофон",14.,MUTED));
                ComboBox::from_id_salt("mic").width(width).truncate().selected_text(&self.devices[self.device].1).show_ui(ui,|ui|{
                    for (i,(_,s)) in self.devices.iter().enumerate(){ui.selectable_value(&mut self.device,i,s);}
                    if ui.button("Обновить список").clicked(){self.devices=audio::devices();self.device=0}
                }).response.on_hover_text(&self.devices[self.device].1);
                ui.add_space(if h<420.{1.}else{8.});
                ui.label(label("Модель распознавания",14.,MUTED));
                let names=[MODELS[0].1,MODELS[1].1,MODELS[2].1,"Только WAV"];
                ComboBox::from_id_salt("model").width(width).truncate().selected_text(names[self.model]).show_ui(ui,|ui|{
                    for (i,s) in names.iter().enumerate(){
                        if ui.selectable_value(&mut self.model,i,*s).changed(){self.status.clear();self.notice.clear();self.exported=None;}
                    }
                });
                ui.add_space(if h<420.{1.}else{8.});
                ui.label(label("Разделение голосов",14.,MUTED));
                ui.add_enabled_ui(self.model!=SPK,|ui|{
                    ComboBox::from_id_salt("voice").width(width).selected_text(if self.model==SPK{"Выключено"}else if self.threshold<0.5{"Мягкое"}else if self.threshold>0.6{"Строгое"}else{"Стандартное"}).show_ui(ui,|ui|{
                        for (n,s) in [(0.4,"Мягкое"),(0.55,"Стандартное"),(0.7,"Строгое")]{ui.selectable_value(&mut self.threshold,n,s);}
                    }).response.on_hover_text("Если один голос получает разные номера, выберите мягкое. Если разные голоса объединяются — строгое.");
                });
            });
            ui.add_space(if h<420.{1.}else{8.});
            ui.separator();
            if self.missing()>0 && self.state==State::Idle{
                let target=if installed(self.model){SPK}else{self.model};
                if ui.add_enabled(!self.update_visible&&self.selection.is_none(),btn("Установить из ZIP…",ui.available_width(),36.,BG,VIOLET)).on_hover_text(format!("{}.zip",MODELS[target].0)).clicked(){
                    match models::pick_zip(target){
                        Ok(Some(path))=>self.begin_with_zip(true,Some((target,path))),
                        Err(e)=>self.notice=e.to_string(),
                        Ok(None)=>{}
                    }
                }
            }
            if self.model==1 {
                if ui.add_enabled(self.state==State::Idle,Checkbox::new(&mut self.fast,label("Экономный режим",15.,INK))).on_hover_text("Большой словарь и основная модель сохраняются. Дополнительная нейросетевая обработка (RNNLM) отключена. Это ускоряет запуск, но может изменить точность.").changed(){
                    let _=fs::write(root().join("fast"),if self.fast{"1"}else{"0"});
                }
                ui.label(label(if self.fast{"Без RNNLM. В тесте около 3 ГБ ОЗУ."}else{"С RNNLM. Запуск может занять несколько минут и более 6 ГБ памяти."},14.,MUTED));
            }else{
                ui.label(label(if self.model==SPK{"Сохраняется только звук."}else{"Аудио и текст сохраняются на этом компьютере."},14.,MUTED));
            }
        });
    }
    fn transcript(&mut self, ui: &mut Ui) {
        let h = ui.available_height();
        card(WHITE).show(ui, |ui| {
            ui.set_min_size(vec2(ui.available_width(), h - 40.));
            ui.horizontal(|ui| {
                ui.label(label("Расшифровка", 21., INK).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let copied = self.copied_until > ui.input(|i| i.time);
                    if ui
                        .add_enabled(
                            !self.lines.is_empty(),
                            btn(
                                if copied {
                                    "Скопировано"
                                } else {
                                    "Копировать"
                                },
                                112.,
                                34.,
                                BG,
                                VIOLET,
                            ),
                        )
                        .clicked()
                    {
                        ui.ctx().copy_text(
                            self.lines
                                .iter()
                                .map(Line::format)
                                .collect::<Vec<_>>()
                                .join("\n"),
                        );
                        self.copied_until = ui.input(|i| i.time) + 1.5;
                        ui.ctx().request_repaint_after(Duration::from_millis(1550));
                    }
                    for (delta, s) in [(2., "A+"), (-2., "A−")] {
                        if ui
                            .add(btn(s, 36., 34., BG, INK))
                            .on_hover_text(if delta > 0. {
                                "Увеличить текст"
                            } else {
                                "Уменьшить текст"
                            })
                            .clicked()
                        {
                            self.font_size = (self.font_size + delta).clamp(14., 30.);
                            let _ = fs::write(root().join("font-size"), self.font_size.to_string());
                        }
                    }
                });
            });
            ui.separator();
            ui.add_enabled_ui(self.state == State::Idle && self.model != SPK, |ui| {
                ui.horizontal(|ui| {
                    ui.label(label("Режим", 14., MUTED));
                    Frame::new()
                        .fill(BG)
                        .corner_radius(12)
                        .inner_margin(3)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 3.;
                                for (after, text) in
                                    [(false, "В прямом эфире"), (true, "После записи")]
                                {
                                    let active = self.deferred == after;
                                    let b = btn(
                                        text,
                                        145.,
                                        34.,
                                        if active { VIOLET } else { BG },
                                        if active { WHITE } else { INK },
                                    );
                                    if ui
                                        .add(b)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        self.deferred = after;
                                        if fs::write(
                                            root().join("timing"),
                                            if after { "after" } else { "live" },
                                        )
                                        .is_err()
                                        {
                                            self.notice = "Не удалось запомнить режим.".into();
                                        }
                                    }
                                }
                            });
                        });
                });
            });
            if self.lines.is_empty() && self.draft.is_empty() {
                ui.add_space(((h - 277.) * 0.46).max(0.));
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(176., 102.), Sense::hover());
                    let p = ui.painter();
                    let a = r.min;
                    for (n, c) in [VIOLET, C::from_rgb(19, 163, 137)].into_iter().enumerate() {
                        let start = a + vec2(4. + n as f32 * 34., 5. + n as f32 * 43.);
                        let panel = Rect::from_min_size(start, vec2(134., 44.));
                        p.rect_filled(
                            panel,
                            15,
                            if n == 0 {
                                C::from_rgb(237, 234, 255)
                            } else {
                                C::from_rgb(215, 247, 239)
                            },
                        );
                        p.circle_filled(start + vec2(22., 22.), 13., c);
                        p.circle_filled(start + vec2(22., 19.), 4., WHITE);
                        p.rect_filled(
                            Rect::from_center_size(start + vec2(22., 27.), vec2(12., 5.)),
                            3,
                            WHITE,
                        );
                        for j in 0..17 {
                            let height = 4.
                                + (j as f32 * 1.25 + n as f32).sin().abs()
                                    * 16.
                                    * (1. - (j as f32 / 9. - 1.).abs());
                            p.rect_filled(
                                Rect::from_center_size(
                                    start + vec2(46. + j as f32 * 4.5, 22.),
                                    vec2(2.6, height),
                                ),
                                2,
                                c,
                            );
                        }
                    }
                    let (title, sub) = if self.model == SPK {
                        ("Только звук", "Запись сохранится в формате WAV.")
                    } else if self.missing() > 0 {
                        (
                            "Скачайте модель один раз",
                            "Или выберите «Установить из ZIP…» в параметрах.",
                        )
                    } else if self.state == State::Processing {
                        (
                            "Расшифровываю запись",
                            "Звук уже сохранён. Готовые реплики появятся здесь.",
                        )
                    } else if self.deferred && self.state == State::Live {
                        ("Идёт запись звука", "Расшифровка начнётся после остановки.")
                    } else if self.deferred {
                        (
                            "Текст появится после записи",
                            "Во время разговора модель не загружается.",
                        )
                    } else if self.state == State::Live {
                        ("Слушаю…", "Говорите в выбранный микрофон.")
                    } else {
                        (
                            "Здесь появится текст разговора",
                            "После паузы программа отметит, кто говорил.",
                        )
                    };
                    ui.label(label(title, 20., INK));
                    ui.label(label(sub, 15., MUTED));
                });
            } else {
                let count = self.participants;
                ui.label(label(
                    format!("Участников: {count}     •     Реплик: {}", self.lines.len()),
                    14.,
                    MUTED,
                ));
                ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .max_height((h - 187.).max(60.))
                    .show(ui, |ui| {
                        for l in &self.lines {
                            let color = [
                                VIOLET,
                                C::from_rgb(9, 129, 114),
                                C::from_rgb(187, 79, 44),
                                C::from_rgb(43, 107, 185),
                            ][l.who.unwrap_or(1).saturating_sub(1) % 4];
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(vec2(26., 26.), Sense::hover());
                                ui.painter().circle_filled(r.center(), 13., color);
                                ui.painter().text(
                                    r.center(),
                                    Align2::CENTER_CENTER,
                                    l.who.map(|n| n.to_string()).unwrap_or("?".into()),
                                    FontId::proportional(14.),
                                    WHITE,
                                );
                                ui.label(label(l.name(), 15., color).strong());
                                ui.label(label(clock(l.sec), 13., MUTED));
                            });
                            ui.label(label(&l.text, self.font_size, INK));
                            ui.add_space(6.);
                        }
                        if !self.draft.is_empty() {
                            ui.label(label(&self.draft, self.font_size, MUTED).italics());
                        }
                    });
            }
        });
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.consume(ctx);
        CentralPanel::default()
            .frame(Frame::new().fill(BG).inner_margin(24))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(42., 42.), Sense::hover());
                    logo(ui.painter(), r);
                    ui.label(label("AveRec", 27., INK).strong());
                    ui.add_space(6.);
                    Frame::new()
                        .fill(C::from_rgb(220, 244, 237))
                        .corner_radius(16)
                        .inner_margin(Margin::symmetric(11, 5))
                        .show(ui, |ui| {
                            ui.label(label("●  Локально", 13., C::from_rgb(14, 117, 99)));
                        });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let b = ui
                            .add(btn("       Мои записи", 152., 41., WHITE, VIOLET))
                            .on_hover_text(records().display().to_string());
                        let a = b.rect.left_center() + vec2(17., -6.);
                        let p = ui.painter();
                        p.rect_stroke(
                            Rect::from_min_size(a, vec2(18., 13.)),
                            3,
                            Stroke::new(1.6, VIOLET),
                            StrokeKind::Middle,
                        );
                        p.line_segment(
                            [a + vec2(1., -2.), a + vec2(8., -2.)],
                            Stroke::new(2., VIOLET),
                        );
                        if b.clicked() {
                            let _ = Command::new("explorer.exe").arg(records()).spawn();
                        }
                        let ready = self.state == State::Idle
                            && self.selection.is_none()
                            && !self.update_visible;
                        if ui
                            .add_enabled(ready, btn("Обновления", 117., 41., WHITE, VIOLET))
                            .on_hover_text("Проверить обновления на GitHub")
                            .clicked()
                        {
                            self.check_updates();
                        }
                        if ui
                            .add_enabled(ready, btn("Сохранить как…", 157., 41., VIOLET, WHITE))
                            .on_hover_text("Сохранить копию аудио и текста · Ctrl+S")
                            .clicked()
                            || (ready && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::S)))
                        {
                            self.notice.clear();
                            self.exported = None;
                            match export::Selection::load(self.last.as_ref()) {
                                Ok(s) => self.selection = Some(s),
                                Err(e) => self.notice = e.to_string(),
                            }
                        }
                    });
                });
                ui.add_space(9.);
                self.timer(ui);
                if let Some(files) = &self.exported {
                    ui.horizontal(|ui| {
                        if ui.link("Открыть папку").clicked() {
                            if let Some(folder) = files[0].parent() {
                                let _ = Command::new("explorer.exe").arg(folder).spawn();
                            }
                        }
                        let names = files
                            .iter()
                            .filter_map(|p| p.file_name())
                            .map(|v| v.to_string_lossy())
                            .collect::<Vec<_>>()
                            .join("  •  ");
                        ui.add(
                            Label::new(label(format!("Сохранено   {names}"), 15., INK)).truncate(),
                        );
                    });
                }
                if !self.notice.is_empty() {
                    ui.label(label(&self.notice, 15., C::from_rgb(176, 49, 71)));
                }
                ui.add_space(9.);
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let height = ui.available_height().max(379.);
                        let width = ui.available_width();
                        ui.spacing_mut().item_spacing.x = 16.;
                        ui.horizontal_top(|ui| {
                            ui.allocate_ui_with_layout(
                                vec2(275., height),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.;
                                    self.settings(ui);
                                },
                            );
                            ui.allocate_ui_with_layout(
                                vec2(width - 291., height),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.;
                                    self.transcript(ui);
                                },
                            );
                        });
                    });
            });
        self.save_dialog(ctx);
        self.update_dialog(ctx);
        if self.preview {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            for e in &ctx.input(|i| i.events.clone()) {
                if let EventImage::Screenshot { image, .. } = e {
                    let mut enc = png::Encoder::new(
                        fs::File::create(".tools/screen.png").unwrap(),
                        image.width() as _,
                        image.height() as _,
                    );
                    enc.set_color(png::ColorType::Rgba);
                    enc.write_header()
                        .unwrap()
                        .write_image_data(
                            &image
                                .pixels
                                .iter()
                                .flat_map(|x| x.to_array())
                                .collect::<Vec<_>>(),
                        )
                        .unwrap();
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
    }
}
use super::Event;
use eframe::egui::Event as EventImage;
pub fn launch() -> eframe::Result<()> {
    let mut view = ViewportBuilder::default()
        .with_inner_size([1050., 744.])
        .with_min_inner_size([852., 650.]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../icon.png")) {
        view = view.with_icon(icon)
    }
    eframe::run_native(
        "AveRec",
        eframe::NativeOptions {
            viewport: view,
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx)))),
    )
}
