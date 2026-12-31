#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! Qenix: небольшой браузер на Rust.
//!
//! Окно состоит из слоёв WebView. Нижний рисует интерфейс (`ui.html`) на всё окно,
//! поверх него кладутся страницы. Их положение зависит от раскладки, см. `Frame`.

mod address;
mod blocker;
mod discord;
mod grab;
mod import;
mod metrics;
#[cfg(windows)]
mod native;
#[cfg(not(windows))]
#[path = "native_stub.rs"]
mod native;
mod network;
mod policy;
mod profiles;
mod store;
mod update;
mod vault;
mod vpn;

use serde::{Deserialize, Serialize};
use native::{Crash, Fullscreen as Cover};
use policy::{Action, Candidate};
use profiles::{Place, Profile};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use store::{Group, Mix, Page, Settings, Store};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy},
    window::{Fullscreen, ResizeDirection, Window, WindowBuilder},
};
use wry::{
    http::{header::CONTENT_TYPE, Response},
    NewWindowResponse, PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder,
};

const APP_NAME: &str = "Qenix";
/// Отдельный номер для панели ИИ, у вкладок такого не бывает.
const AI: TabId = TabId::MAX;
/// Номер интерфейса в сообщениях о падениях.
const UI: TabId = TabId::MAX - 1;

/// Что можно спросить у ИИ о тексте: название в меню и код.
pub const QUESTIONS: [(&str, &str); 3] = [("Объяснить", "explain"), ("Пересказать", "retell"), ("Перевести", "translate")];

/// Высота эквалайзера под страницей.
const DOCK: f64 = 226.0;
/// Просвет между двумя страницами, за него тянут границу.
const GAP: f64 = 8.0;

/// Отступы страницы от краёв окна. Интерфейс получает эти же числа и рисует себя по ним.
#[derive(Clone, Copy, Serialize)]
struct Frame {
    top: f64,
    left: f64,
    /// Полоска по краям, за которую тянут окно без рамки.
    edge: f64,
    /// Ширина панели ИИ, 0 если закрыта.
    ai: f64,
    /// Высота заголовка панели ИИ.
    ai_top: f64,
    /// Высота эквалайзера, 0 если закрыт.
    dock: f64,
}

/// Две страницы рядом.
#[derive(Clone, Copy)]
struct Split {
    left: TabId,
    right: TabId,
    /// Доля левой страницы.
    ratio: f64,
}

/// Показания эквалайзера со страницы.
#[derive(Serialize, Deserialize)]
struct MixInfo {
    level: f64,
    at: f64,
    playing: bool,
    trouble: String,
}

/// Файл, найденный на странице.
#[derive(Serialize, Deserialize)]
struct PageFile {
    kind: String,
    url: String,
    #[serde(default)]
    small: String,
    w: u32,
    h: u32,
}

#[derive(Serialize, Deserialize)]
struct PageFiles {
    list: Vec<PageFile>,
    /// Сколько плееров отдают видео потоком, а не файлом.
    streams: u32,
}

/// Что пользователь выбрал в меню страницы.
#[derive(Clone)]
pub enum Picked {
    Ask(&'static str, String),
    Save(String),
    Private(String),
}

/// Обновление Qenix.
#[derive(Clone, Default, Serialize)]
struct Fresh {
    /// Пусто, checking, latest, found, loading, ready или failed.
    state: &'static str,
    found: Option<update::Found>,
}

/// Что известно о VPN и прокси.
#[derive(Clone, Default, Serialize)]
struct Net {
    /// off, checking, ok или fail.
    state: &'static str,
    /// Код страны, которую видят сайты.
    country: String,
    warp: bool,
}

type TabId = u32;

enum Msg {
    Ui(UiCommand),
    Key(TabId, String),
    Load(TabId, PageLoadEvent, String),
    Title(TabId, String),
    Blocked(TabId),
    Frozen(TabId, bool),
    DownloadStarted(TabId, String, PathBuf),
    DownloadProgress(PathBuf, u64, u64),
    DownloadDone(TabId, String, Option<PathBuf>, bool),
    Crashed(TabId, Crash),
    Processes(Vec<Process>),
    /// Движок услышал звук на странице.
    Audio(TabId, bool),
    Zoom(TabId, f64),
    Picked(TabId, Picked),
    Discord(discord::State),
    /// Ответ страницы Cloudflare целиком.
    Trace(String),
    /// WARP ответил при запуске Qenix.
    WarpUp(vpn::Outcome),
    /// Ответ о новой версии. Второе: спрашивал сам пользователь.
    Update(Result<Option<update::Found>, ()>, bool),
    Installed(Result<String, String>),
    Vpn(vpn::Outcome),
    /// На передний план вышло другое окно.
    Foreground,
    /// Браузер запустили ещё раз.
    Outside(Vec<String>),
    OpenTab(String),
    Notice(String),
}

/// Процесс движка.
pub struct Process {
    pub pid: u32,
    pub kind: &'static str,
    /// Главные фреймы страниц, которые в нём живут.
    pub frames: Vec<u32>,
}

/// Команды от интерфейса.
#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "camelCase")]
enum UiCommand {
    Ready,
    Go { text: String },
    Open { url: String },
    NewTab,
    CloseTab { id: TabId },
    SelectTab { id: TabId },
    CloseEmpty,
    MoveTab { id: TabId, to: usize },
    Key { what: String },
    Reload,
    Panel { name: Option<String> },
    RemoveBookmark { url: String },
    RemoveHistory { url: String, at: u64 },
    ClearHistory,
    Settings { settings: Settings },
    Import,
    ToggleSite,
    IslandPlay,
    IslandHover,
    TabMenu { id: TabId },
    GroupMenu { id: u32 },
    GroupToggle { id: u32 },
    GroupName { id: u32, name: String },
    CloseOthers,
    GroupSite,
    Reader,
    DarkSite,
    /// 1 крупнее, -1 мельче, 0 вернуть 100%.
    Zoom { step: i32 },
    Vpn,
    NetCheck,
    UpdateCheck,
    ChooseDefault,
    UpdateNow,
    UpdateFile { data: String },
    More,
    Split,
    SplitAt { ratio: f64 },
    Mixer { open: bool },
    Mix { id: TabId, mix: Mix },
    MixPad { id: TabId, n: u8 },
    MixScope { id: TabId, everywhere: bool },
    MixSeek { id: TabId, part: f64 },
    MixPlay { id: TabId },
    Ask { kind: String },
    Grab { url: String },
    OpenProfile { id: u32 },
    NewProfile { name: String },
    RenameProfile { id: u32, name: String },
    RemoveProfile { id: u32 },
    Private,
    Wallpaper { data: Option<String> },
    Logins,
    ImportPasswords { csv: String },
    FillLogin { id: usize },
    RemoveLogin { id: usize },
    ClearLogins,
    IslandPin,
    Translate,
    ImportHistory,
    ExtensionsFolder,
    Restart,
    RevealDownload { id: u32 },
    CancelDownload { id: u32 },
    ClearDownloads,
    IslandOpen,
    IslandClose,
    SleepTab { id: TabId },
    KeepAwake { id: TabId },
    Ai { open: bool },
    AiToTab,
    Minimize,
    Maximize,
    Close,
    Drag,
    Resize { edge: String },
}

pub enum MenuItem {
    Item(u32, String),
    Sub(String, Vec<MenuItem>),
    Line,
}

struct Tab {
    id: TabId,
    group: Option<u32>,
    /// Закреплена слева. Случайно такую вкладку не закрыть.
    pinned: bool,
    /// Нет WebView, пока вкладка пустая или восстановлена, но ещё не открывалась.
    view: Option<WebView>,
    url: String,
    title: String,
    loading: bool,
    /// Когда вкладку видели последний раз.
    seen: Instant,
    /// На странице есть набранный, но не отправленный текст.
    dirty: bool,
    /// Страница получила микрофон или камеру.
    call: bool,
    playing: bool,
    /// Последним играло видео, а не просто звук.
    video: bool,
    /// Отношение ширины видео к высоте.
    aspect: f64,
    /// Трансляция: демонстрация экрана или камера. Паузы и прогресса у неё нет.
    live: bool,
    track: Track,
    /// Начало и конец трека, секунды Unix.
    clock: (u64, u64),
    /// Звук заметил только движок, сам сайт о плеере не сообщил.
    heard: bool,
    heard_at: Option<Instant>,
    downloads: u32,
    /// Скрипты остановлены, страница в памяти.
    frozen: bool,
    /// Выгружена, памяти не занимает.
    asleep: bool,
    /// Просим ли у сайта тёмную тему и перекрашивает ли его движок.
    dark: (bool, bool),
    zoom: f64,
    /// Сайт, который сейчас переводим, и сколько раз пробовали.
    translating: Option<(String, u8)>,
    /// Эквалайзер, если его трогали.
    mix: Option<Mix>,
    /// Ручки изменились, а страница об этом ещё не знает.
    mix_stale: bool,
    /// Виден ли WebView сейчас: лишний раз движок не дёргаем.
    shown: bool,
    crashed: Option<Instant>,
    blocked: u32,
    blocking: Rc<Blocking>,
}

/// Состояние блокировщика вкладки. Его читает обработчик запросов движка.
pub struct Blocking {
    pub on: Cell<bool>,
    /// Адрес открытой страницы: многие правила действуют только на чужие запросы.
    pub page: RefCell<String>,
}

#[derive(Serialize)]
struct Download {
    id: u32,
    name: String,
    site: String,
    received: u64,
    total: u64,
    /// loading, done или failed.
    state: &'static str,
    #[serde(skip)]
    url: String,
    #[serde(skip)]
    path: PathBuf,
}

#[derive(Serialize)]
struct TabState<'a> {
    id: TabId,
    url: &'a str,
    title: &'a str,
    loading: bool,
    asleep: bool,
    group: Option<u32>,
    pinned: bool,
}

impl<'a> TabState<'a> {
    fn of(tab: &'a Tab) -> Self {
        Self { id: tab.id, url: &tab.url, title: &tab.title, loading: tab.loading, asleep: tab.asleep, group: tab.group, pinned: tab.pinned }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UiState<'a> {
    tabs: Vec<TabState<'a>>,
    groups: &'a [Group],
    dark: bool,
    zoom: f64,
    active: TabId,
    back: bool,
    forward: bool,
    bookmarked: bool,
    panel: Option<&'a str>,
    settings: &'a Settings,
    engines: Vec<(&'a str, &'a str)>,
    assistants: Vec<(&'a str, &'a str)>,
    frame: Frame,
    maximized: bool,
    blocked: u32,
    blocking: bool,
    /// Открыта страница, а не стартовый экран.
    page: bool,
    game: bool,
    island: Option<Island<'a>>,
    /// Сколько файлов скачивается и сколько всего в списке.
    downloads: (usize, usize),
    agents: &'static [(&'static str, &'static str)],
    rules: usize,
    translated: bool,
    /// Сколько сохранённых входов подходит этой странице и сколько их всего.
    logins: (usize, usize),
    /// Настройки, которые заработают только после перезапуска.
    restart: bool,
    net: &'a Net,
    fresh: &'a Fresh,
    version: &'static str,
    installed: bool,
    /// Собран ли этот Qenix с номером приложения Discord.
    discord: bool,
    discord_note: String,
    /// На текущей вкладке звук меняет эквалайзер.
    mixed: bool,
    /// Идёт ли связь этого запуска через прокси или VPN.
    tunnel: bool,
    profile: Option<&'a Profile>,
    profiles: &'a [Profile],
    private: bool,
    split: Option<SplitState>,
    mixer: Option<MixerState<'a>>,
}

/// Две страницы рядом: отступ и ширина каждой.
#[derive(Serialize)]
struct SplitState {
    left: TabId,
    right: TabId,
    panes: [(f64, f64); 2],
}

#[derive(Serialize)]
struct MixerState<'a> {
    id: TabId,
    title: String,
    url: &'a str,
    art: &'a str,
    mix: Mix,
    /// Ручки общие для всех сайтов.
    everywhere: bool,
}

#[derive(Default, Deserialize)]
struct Track {
    title: String,
    artist: String,
    art: String,
}

/// Музыка или видео в фоновой вкладке.
#[derive(Serialize)]
struct Island<'a> {
    title: String,
    art: &'a str,
    live: bool,
    video: bool,
    url: &'a str,
    playing: bool,
    /// Островок раскрыт.
    open: bool,
    pinned: bool,
    width: f64,
}

#[derive(Serialize, Default, Clone, Copy)]
struct Load {
    /// Байты.
    memory: u64,
    /// Проценты.
    cpu: f64,
    gpu: f64,
}

impl Load {
    fn add(&mut self, other: Load, share: f64) {
        self.memory += (other.memory as f64 * share) as u64;
        self.cpu += other.cpu * share;
        self.gpu += other.gpu * share;
    }
}

#[derive(Serialize)]
struct TaskRow {
    id: TabId,
    state: &'static str,
    keep: bool,
    load: Load,
}

#[derive(Serialize)]
struct Tasks {
    total: Load,
    count: usize,
    /// Занятость памяти всего компьютера, %.
    system: u32,
    gpu: bool,
    startup: u64,
    open_ms: u64,
    /// Для отчёта: версия Qenix, движок, число ядер.
    about: String,
    tabs: Vec<TaskRow>,
    other: Vec<(String, Load)>,
}

/// Высота строки с названием и кнопками в раскрытом островке.
const ISLAND_HEAD: f64 = 40.0;
/// Высота карточки трека.
const ISLAND_CARD: f64 = 128.0;
/// Ширина закрытой чёлки, как в ui.html.
const ISLAND_WIDTH: f64 = 236.0;
const ISLAND_SLIDE: Duration = Duration::from_millis(220);

/// Раскрытый островок. Пока он закрыт, этого состояния нет и ничего не считается.
struct OpenIsland {
    /// Раскрывается или складывается.
    opening: bool,
    since: Instant,
    /// Не складывать, когда мышь ушла.
    pinned: bool,
    outside: Option<Instant>,
    /// По островку щёлкали, клавиатура сейчас у него.
    used: bool,
    next: Option<Instant>,
}

/// Диспетчер задач существует, только пока открыта его панель.
struct Monitor {
    gpu: Option<metrics::Gpu>,
    previous: HashMap<u32, u64>,
    at: Instant,
    next: Option<Instant>,
}

struct App {
    // Порядок полей важен: WebView должны закрыться раньше контекста и окна.
    tabs: Vec<Tab>,
    ai: Option<WebView>,
    ui: WebView,
    context: WebContext,
    #[cfg(target_os = "linux")]
    fixed: gtk::Fixed,
    window: Window,
    proxy: EventLoopProxy<Msg>,
    store: Store,
    active: TabId,
    next_id: TabId,
    closed: Vec<String>,
    panel: Option<String>,
    fullscreen: bool,
    maximized: bool,
    exit: bool,
    minimized: bool,
    /// Полноэкранная программа и где она.
    cover: Cover,
    /// Сайты, которые тёмные сами по себе. Движку их перекрашивать нельзя.
    shades: std::collections::HashMap<String, bool>,
    hidden_since: Option<Instant>,
    /// Что изменилось с прошлого обновления интерфейса.
    stale: Cell<bool>,
    stale_tabs: Vec<TabId>,
    want_address: Cell<bool>,
    /// Будильники. Когда все пустые, программа спит до следующего события.
    policy_at: Option<Instant>,
    save_at: Option<Instant>,
    cover_at: Option<Instant>,
    monitor: Option<Monitor>,
    /// Вкладка, в которой последней играл звук.
    island: Option<TabId>,
    island_open: Option<OpenIsland>,
    /// Вкладка, страница которой сейчас оформлена под островок.
    styled: Option<TabId>,
    downloads: Vec<Download>,
    stale_downloads: bool,
    dir: PathBuf,
    place: Place,
    profiles: Vec<Profile>,
    split: Option<Split>,
    mixer: bool,
    /// Вкладка, с которой эквалайзер сейчас получает показания.
    mix_watch: Option<TabId>,
    mix_at: Option<Instant>,
    /// Ждём от этой вкладки текст: что с ним делать и до какого времени.
    pick: Option<(TabId, String, Instant)>,
    /// Вопрос, который нужно вставить в чат, когда он откроется.
    paste: Option<String>,
    probe: Option<WebView>,
    probe_at: Option<Instant>,
    net: Net,
    fresh: Fresh,
    installed: bool,
    /// Канал к Discord, открывается при первой музыке.
    discord: Option<std::sync::mpsc::Sender<Option<discord::Song>>>,
    song: Option<discord::Song>,
    discord_state: Option<discord::State>,
    update_at: Option<Instant>,
    /// Группа, которой нужно дать имя.
    want_name: Option<u32>,
    vault: vault::Vault,
    stale_logins: bool,
    audio_at: Option<Instant>,
    ready_ms: u64,
    open_ms: u64,
    started: Instant,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Ошибка запуска: {error}");
        #[cfg(windows)]
        native::show_error(&format!(
            "Qenix не смог запуститься. Проверь, установлен ли Microsoft Edge WebView2 Runtime.\n\n{error}"
        ));
        std::process::exit(1);
    }
}

fn data_dir() -> PathBuf {
    std::env::var_os("ISKRA_DATA")
        .map(PathBuf::from)
        // У версии из Store своя папка: Windows хранит её отдельно, и две копии не мешают друг другу.
        .or_else(|| dirs::data_local_dir().map(|d| d.join(if native::store_id().is_some() { "Qenix" } else { "Iskra" })))
        .unwrap_or_else(|| PathBuf::from("iskra-data"))
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let started = Instant::now();
    update::remember_exe();
    let root = data_dir();
    let mut arguments = std::env::args().skip(1);
    if std::env::args().nth(1).as_deref() == Some(profiles::CLEAN) {
        profiles::clean(&root, &arguments.nth(1).unwrap_or_default());
        return Ok(());
    }
    let (place, addresses) = profiles::place(root, arguments);
    let dir = place.dir.clone();
    std::fs::create_dir_all(&dir)?;
    profiles::sweep(&place.root);
    let again = std::env::var_os("ISKRA_WAIT").is_some();
    if again {
        std::env::remove_var("ISKRA_WAIT");
        std::thread::sleep(Duration::from_secs(1));
    }
    if !native::claim_instance(&dir, &addresses) {
        return Ok(());
    }
    let event_loop: EventLoop<Msg> = EventLoopBuilder::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let home = profiles::dir(&place.root, place.id);
    let store = if place.private { Store::temporary(&home) } else { Store::open(&dir) };
    PRIVATE.set(place.private).ok();
    BROWSER_ARGS.set(browser_args(&store.data.settings)).ok();
    // В приватном окне расширения не нужны: они видят все страницы.
    EXTENSIONS.set(store.data.settings.extensions && !place.private).ok();
    let store_vpn = store.data.settings.vpn;
    let builder = WindowBuilder::new()
        .with_title(APP_NAME)
        .with_decorations(store.data.settings.system_frame)
        .with_background_color((20, 22, 24, 255))
        .with_inner_size(LogicalSize::new(1280.0, 820.0))
        .with_min_inner_size(LogicalSize::new(720.0, 420.0));
    #[cfg(windows)]
    let builder = {
        use tao::platform::windows::WindowBuilderExtWindows;
        use tao::{platform::windows::IconExtWindows, window::Icon};
        // Значок лежит в самом exe под номером 1.
        builder.with_undecorated_shadow(true).with_window_icon(Icon::from_resource(1, None).ok())
    };
    let window = builder.build(&event_loop)?;

    let mut context = WebContext::new(Some(dir.join("webview")));

    #[cfg(target_os = "linux")]
    let fixed = {
        use gtk::prelude::*;
        use tao::platform::unix::WindowExtUnix;
        let fixed = gtk::Fixed::new();
        window.default_vbox().unwrap().pack_start(&fixed, true, true, 0);
        fixed.show_all();
        fixed
    };

    // Сразу после закрытия движок ещё завершается и может отказать новому запуску
    // с другими параметрами. Даём ему немного времени.
    let mut attempt = 0;
    let ui = loop {
        let builder = ui_builder(&mut context, &proxy, &home).with_bounds(inset(&window, 0.0, 0.0, 0.0, 0.0));
        #[cfg(windows)]
        let builder = {
            use wry::WebViewBuilderExtWindows;
            let folder = dir.join("extensions");
            // Расширения общие для всего браузера, поэтому загружаем их один раз, вместе с интерфейсом.
            if EXTENSIONS.get() == Some(&true) && std::fs::create_dir_all(&folder).is_ok() {
                builder.with_extensions_path(folder)
            } else {
                builder
            }
        };
        match build(
            builder,
            &window,
            #[cfg(target_os = "linux")]
            &fixed,
        ) {
            Ok(view) => break view,
            Err(_) if attempt < 10 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(300));
            }
            Err(error) => return Err(error.into()),
        }
    };
    {
        let send = |make: fn(Crash) -> Msg| {
            let proxy = proxy.clone();
            move |x| drop(proxy.send_event(make(x)))
        };
        native::on_crash(&ui, send(|c| Msg::Crashed(UI, c)));
        // Интерфейс простой, большие кэши движка ему не нужны.
        native::set_low_memory(&ui, true);
        let (front, outside) = (proxy.clone(), proxy.clone());
        native::watch_foreground(move || drop(front.send_event(Msg::Foreground)));
        native::listen(&dir, move |list| drop(outside.send_event(Msg::Outside(list))));
    }

    let mut app = App {
        tabs: vec![],
        ai: None,
        ui,
        context,
        #[cfg(target_os = "linux")]
        fixed,
        window,
        proxy,
        store,
        active: 0,
        next_id: 1,
        closed: vec![],
        panel: None,
        fullscreen: false,
        maximized: false,
        exit: false,
        minimized: false,
        cover: Cover::None,
        shades: Default::default(),
        hidden_since: None,
        stale: Cell::new(true),
        stale_tabs: vec![],
        want_address: Cell::new(false),
        policy_at: None,
        save_at: None,
        cover_at: None,
        monitor: None,
        island: None,
        island_open: None,
        styled: None,
        downloads: vec![],
        stale_downloads: false,
        want_name: None,
        vault: vault::Vault::open(&dir),
        stale_logins: false,
        audio_at: None,
        dir: dir.clone(),
        profiles: profiles::list(&place.root),
        split: None,
        mixer: false,
        mix_watch: None,
        mix_at: None,
        pick: None,
        paste: None,
        probe: None,
        probe_at: None,
        net: Net { state: "off", ..Default::default() },
        fresh: Fresh::default(),
        installed: update::installed() || native::store_id().is_some(),
        discord: None,
        song: None,
        discord_state: None,
        // Не мешаем запуску: новую версию ищем чуть позже.
        update_at: Some(Instant::now() + Duration::from_secs(if cfg!(debug_assertions) { 2 } else { 40 })),
        ready_ms: 0,
        open_ms: 0,
        started,
        place,
    };
    // Списки рекламы одни на все профили.
    blocker::start(&app.place.root, native::download);
    if store_vpn {
        // Связь могла не подняться после перезагрузки компьютера.
        app.net.state = "checking";
        let proxy = app.proxy.clone();
        std::thread::spawn(move || drop(proxy.send_event(Msg::WarpUp(vpn::connect()))));
    }
    app.restore(addresses, again);
    if tunnel() && !store_vpn {
        app.check_net();
    }

    event_loop.run(move |event, _, flow| {
        match event {
            Event::NewEvents(tao::event::StartCause::Init) => *flow = ControlFlow::Wait,
            Event::UserEvent(msg) => app.handle(msg),
            Event::WindowEvent { event: WindowEvent::Resized(_), .. }
            | Event::WindowEvent { event: WindowEvent::ScaleFactorChanged { .. }, .. } => app.resized(),
            Event::WindowEvent { event: WindowEvent::Focused(true), .. } => app.set_cover(Cover::None),
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => app.exit = true,
            Event::MainEventsCleared => {
                if app.exit || app.tabs.is_empty() {
                    app.save_session();
                    app.store.close();
                    app.place.leave();
                    *flow = ControlFlow::Exit;
                } else {
                    app.settle();
                    *flow = app.deadline().map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
                }
            }
            _ => {}
        }
    })
}

static BROWSER_ARGS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
static PRIVATE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

fn tunnel() -> bool {
    BROWSER_ARGS.get().is_some_and(|a| a.contains("--proxy-server="))
}

fn dark_fix(on: bool) -> String {
    format!("(document[Symbol.for('iskra.dark')] || (() => {{}}))({on})")
}

/// Следующая ступень масштаба, те же, что в Chrome.
fn zoom_next(now: f64, step: i32) -> f64 {
    const STEPS: [f64; 17] = [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0];
    match step {
        0 => 1.0,
        s if s > 0 => STEPS.into_iter().find(|z| *z > now + 0.004).unwrap_or(5.0),
        _ => STEPS.into_iter().rev().find(|z| *z < now - 0.004).unwrap_or(0.25),
    }
}

/// Включены ли расширения в этом запуске.
static EXTENSIONS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Параметры движка. Защиту (песочницу, изоляцию сайтов, SmartScreen, сертификаты) не трогаем.
fn browser_args(settings: &Settings) -> String {
    // По умолчанию wry выключает SmartScreen, поэтому список задаём сами.
    let mut args = String::from("--disable-features=msWebOOUI,msPdfOOUI");
    // Иначе во весь экран видео рисуется отдельным слоем видеокарты поверх страницы,
    // и кнопки плеера под ним не видно. Декодирует видео по-прежнему видеокарта.
    args.push_str(" --disable-direct-composition-video-overlays");
    if settings.mode != "max" {
        // Вкладки одного сайта живут в общем процессе. Разные сайты по-прежнему изолированы.
        args.push_str(" --process-per-site");
    }
    let proxy = if settings.vpn {
        Some(format!("socks5://{}", vpn::ADDRESS))
    } else {
        network::proxy(&settings.proxy).filter(|_| settings.proxy_on)
    };
    if let Some(proxy) = proxy {
        // Иначе видеозвонки и некоторые сайты увидели бы настоящий адрес в обход прокси.
        args.push_str(" --force-webrtc-ip-handling-policy=disable_non_proxied_udp");
        args.push_str(" --proxy-server=");
        args.push_str(&proxy);
    }
    if matches!(settings.mode.as_str(), "memory" | "game") {
        args.push_str(" --disk-cache-size=67108864"); // 64 МБ
    }
    args
}

/// Прямоугольник с отступами от краёв окна.
fn inset(window: &Window, top: f64, left: f64, right: f64, bottom: f64) -> Rect {
    let size = window.inner_size().to_logical::<f64>(window.scale_factor());
    Rect {
        position: wry::dpi::LogicalPosition::new(left, top).into(),
        size: wry::dpi::LogicalSize::new(
            (size.width - left - right).max(1.0),
            (size.height - top - bottom).max(1.0),
        )
        .into(),
    }
}

fn build(
    builder: WebViewBuilder,
    #[cfg_attr(target_os = "linux", allow(unused))] window: &Window,
    #[cfg(target_os = "linux")] fixed: &gtk::Fixed,
) -> wry::Result<WebView> {
    #[cfg(target_os = "linux")]
    {
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(fixed)
    }
    #[cfg(windows)]
    {
        use wry::WebViewBuilderExtWindows;
        // Параметры обязаны совпадать у всех WebView с общей папкой данных.
        builder
            .with_additional_browser_args(BROWSER_ARGS.get().map_or("", String::as_str))
            .with_browser_extensions_enabled(EXTENSIONS.get() == Some(&true))
            .with_incognito(PRIVATE.get() == Some(&true))
            .build_as_child(window)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    builder.build_as_child(window)
}

fn is_ui_url(url: &str) -> bool {
    url.starts_with("iskra://localhost/") || url.starts_with("http://iskra.localhost/")
}

fn ui_builder<'a>(context: &'a mut WebContext, proxy: &EventLoopProxy<Msg>, dir: &std::path::Path) -> WebViewBuilder<'a> {
    let proxy = proxy.clone();
    let wallpaper = dir.join("wallpaper.jpg");
    WebViewBuilder::new_with_web_context(context)
        .with_custom_protocol("iskra".into(), move |_, request| {
            if request.uri().path() == "/wallpaper" {
                let image = std::fs::read(&wallpaper).unwrap_or_default();
                return Response::builder().header(CONTENT_TYPE, "image/jpeg").body(image.into()).unwrap();
            }
            Response::builder()
                .header(CONTENT_TYPE, "text/html; charset=utf-8")
                .header(
                    "Content-Security-Policy",
                    "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src 'self' https: http: data:",
                )
                .body(include_bytes!("ui.html").as_slice().into())
                .unwrap()
        })
        .with_url("iskra://localhost/")
        // Интерфейс имеет полный доступ к командам, поэтому уводить его на чужой адрес нельзя.
        .with_navigation_handler(|url| is_ui_url(&url))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_ipc_handler(move |request| {
            if !is_ui_url(&request.uri().to_string()) {
                return;
            }
            match serde_json::from_str(request.body()) {
                Ok(command) => drop(proxy.send_event(Msg::Ui(command))),
                Err(error) => eprintln!("непонятная команда интерфейса: {error}"),
            }
        })
}

fn file_name(path: Option<PathBuf>, url: &str) -> String {
    path.as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| url.rsplit('/').next().unwrap_or("файл").to_string())
}

/// Названия цветов групп, сами цвета в ui.html.
const COLORS: [&str; 7] = ["Оранжевый", "Синий", "Зелёный", "Розовый", "Жёлтый", "Фиолетовый", "Серый"];

fn group_name(group: &Group) -> String {
    if group.name.is_empty() {
        format!("Группа {}", COLORS[group.color as usize % COLORS.len()].to_lowercase())
    } else {
        group.name.clone()
    }
}

/// Картинка приходит из интерфейса строкой base64.
fn from_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes().filter(|c| *c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | value as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

fn import_root() -> PathBuf {
    std::env::var_os("ISKRA_IMPORT").map(PathBuf::from).or_else(dirs::data_local_dir).unwrap_or_default()
}

fn add_named(rows: &mut Vec<(String, Load)>, name: &str, load: Load, share: f64) {
    match rows.iter_mut().find(|r| r.0 == name) {
        Some(row) => row.1.add(load, share),
        None => {
            let mut sum = Load::default();
            sum.add(load, share);
            rows.push((name.into(), sum));
        }
    }
}

/// Заполняет видимую форму входа. Отправить её пользователь должен сам.
/// Без его нажатия (`auto`) заполняет только пустые поля и не трогает курсор.
const FILL_LOGIN: &str = r#"(([host, user, password, auto]) => {
    if (location.hostname !== host) return;
    const seen = (e) => e.offsetWidth > 0 && e.offsetHeight > 0 && !e.disabled && !e.readOnly;
    const all = [...document.querySelectorAll('input')].filter(seen);
    const put = (e, text) => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, text);
        for (const name of ['input', 'change']) e.dispatchEvent(new Event(name, { bubbles: true }));
    };
    const secret = all.find((e) => e.type === 'password');
    const names = all.filter((e) => ['text', 'email', 'tel', ''].includes(e.type));
    const hint = (e) => /user|login|e-?mail|phone|account|identifier/i.test(e.name + ' ' + e.id + ' ' + e.autocomplete + ' ' + e.type);
    const before = secret && names.filter((e) => e.compareDocumentPosition(secret) & 4 && e.form === secret.form).pop();
    const name = before || names.find(hint);
    if (auto && ((secret && secret.value) || (name && name.value && name.value.toLowerCase() !== user.toLowerCase()))) return;
    if (name && !(auto && name.value)) put(name, user);
    if (secret) { put(secret, password); if (!auto) secret.focus(); } else if (name && !auto) name.focus();
})(__DATA__)"#;

/// Пауза или продолжение, см. inject.js.
const TOGGLE_MEDIA: &str = "document[Symbol.for('iskra.player')]?.toggle()";

fn new_token() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("системный генератор случайных чисел недоступен");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl App {
    // ---------- вкладки ----------

    /// `again`: Qenix перезапустили кнопкой, всё должно остаться как было.
    fn restore(&mut self, addresses: Vec<String>, again: bool) {
        let session = std::mem::take(&mut self.store.data.session);
        for page in session {
            let id = self.add_tab(page.url, page.title);
            let known = page.group.filter(|g| self.store.data.groups.iter().any(|x| x.id == *g));
            if let Some(tab) = self.tab_mut(id) {
                tab.pinned = page.pinned;
                tab.group = known.filter(|_| !page.pinned);
            }
        }
        self.regroup();
        // После обычного запуска группы свёрнуты: открывает их только сам пользователь.
        if !again {
            self.store.data.groups.iter_mut().for_each(|g| g.collapsed = true);
        }
        let last = self.tabs.get(self.store.data.active).filter(|t| again || t.group.is_none()).map(|t| t.id);
        let mut opened = vec![];
        for text in addresses.into_iter().filter(|a| a != profiles::SHOW) {
            if let Some(url) = address::resolve(&text, &self.store.data.settings.engine) {
                opened.push(self.add_tab(url, String::new()));
            }
        }
        // Для честного сравнения с другими браузерами: они сразу грузят все вкладки.
        if std::env::var_os("ISKRA_LOAD_ALL").is_some() {
            for id in &opened {
                self.select(*id);
            }
        }
        if let Some(id) = opened.last() {
            self.select(*id);
        } else if let Some(id) = last {
            self.select(id);
        } else {
            self.new_tab();
        }
    }

    fn add_tab(&mut self, url: String, title: String) -> TabId {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab {
            id,
            group: None,
            pinned: false,
            view: None,
            url,
            title,
            loading: false,
            seen: Instant::now(),
            dirty: false,
            call: false,
            playing: false,
            video: false,
            aspect: 16.0 / 9.0,
            live: false,
            track: Track::default(),
            clock: (0, 0),
            heard: false,
            heard_at: None,
            downloads: 0,
            frozen: false,
            asleep: false,
            dark: (false, false),
            zoom: 1.0,
            translating: None,
            mix: None,
            mix_stale: false,
            shown: false,
            crashed: None,
            blocked: 0,
            blocking: Rc::new(Blocking { on: Cell::new(true), page: RefCell::default() }),
        });
        id
    }

    fn new_tab(&mut self) {
        let id = self.add_tab(String::new(), String::new());
        self.select(id);
        self.focus_address();
    }

    fn open_tab(&mut self, url: String) {
        let id = self.add_tab(url, String::new());
        // Ставим рядом с текущей, как в привычных браузерах.
        if let Some(current) = self.index(self.active) {
            let mut tab = self.tabs.pop().unwrap();
            tab.group = self.tabs[current].group;
            self.tabs.insert(current + 1, tab);
            // Закреплённые остаются слева.
            self.regroup();
        }
        self.select(id);
    }

    fn index(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn current(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == self.active)
    }

    fn tab_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn select(&mut self, id: TabId) {
        let Some(index) = self.index(id) else { return };
        let before = self.active;
        self.active = id;
        if let Some(previous) = self.tab_mut(before) {
            previous.seen = Instant::now();
            // Уходим от видео или музыки: островок появляется, даже если раньше его убрали.
            if previous.playing && !self.visible(before) {
                self.island = Some(before);
            }
        }
        if let Some(group) = self.tabs[index].group {
            for g in self.store.data.groups.iter_mut().filter(|g| g.id == group) {
                g.collapsed = false;
            }
        }
        self.fold_island();
        self.panel = None;
        self.monitor = None;
        self.leave_fullscreen();
        self.wake_visible();
        if self.island.is_none() {
            // Играть могла и вторая страница из пары.
            self.island = self.tabs.iter().find(|t| t.playing && !self.visible(t.id)).map(|t| t.id);
        }
        self.layout();
        self.sync();
        self.focus_page();
    }

    /// Куда перейти, когда текущая вкладка исчезла: сначала сосед из той же группы, потом
    /// ближайшая обычная вкладка. В чужую группу и на закреплённую сам Qenix не переходит.
    fn neighbour(&self, index: usize, group: Option<u32>) -> Option<TabId> {
        let nearest = |fits: &dyn Fn(&Tab) -> bool| {
            let all = self.tabs.iter().enumerate().filter(|(_, t)| fits(t));
            all.min_by_key(|(i, _)| if *i >= index { 2 * (i - index) } else { 2 * (index - i) - 1 }).map(|(_, t)| t.id)
        };
        group.and_then(|g| nearest(&|t| t.group == Some(g))).or_else(|| nearest(&|t| t.group.is_none() && !t.pinned))
    }

    fn close(&mut self, id: TabId) {
        let Some(index) = self.index(id) else { return };
        // Последнюю пустую вкладку закрывать незачем: вместо неё появилась бы такая же.
        if self.tabs[index].url.is_empty() && self.tabs.len() > 1 && id == self.active && self.split.is_none() {
            let lonely = !self.tabs.iter().any(|t| t.id != id && t.group.is_none() && !t.pinned);
            if lonely {
                return;
            }
        }
        let tab = self.tabs.remove(index);
        self.regroup();
        // Вторая страница остаётся на весь экран.
        let partner = self.split.filter(|s| s.left == id || s.right == id).map(|s| if s.left == id { s.right } else { s.left });
        if partner.is_some() {
            self.split = None;
        }
        if !tab.url.is_empty() {
            self.closed.push(tab.url);
        }
        if self.tabs.is_empty() {
            return; // Цикл событий увидит, что вкладок нет, и закроет окно.
        }
        if id == self.active {
            match partner.or_else(|| self.neighbour(index, tab.group)) {
                Some(next) => self.select(next),
                None => self.new_tab(),
            }
        } else {
            self.layout();
            self.sync();
        }
    }

    fn step(&mut self, delta: isize) {
        if let Some(index) = self.index(self.active) {
            let next = (index as isize + delta).rem_euclid(self.tabs.len() as isize);
            self.select(self.tabs[next as usize].id);
        }
    }

    // ---------- две страницы рядом ----------

    /// Пара, если сейчас открыта одна из её вкладок.
    fn pair(&self) -> Option<Split> {
        self.split.filter(|s| s.left == self.active || s.right == self.active)
    }

    fn visible(&self, id: TabId) -> bool {
        id == self.active || self.pair().is_some_and(|s| s.left == id || s.right == id)
    }

    /// Создаёт и готовит страницы, которые сейчас должны быть видны.
    fn wake_visible(&mut self) {
        let ids: Vec<TabId> = self.tabs.iter().map(|t| t.id).filter(|id| self.visible(*id)).collect();
        for id in ids {
            self.unstyle(id);
            if self.island == Some(id) && id != self.active {
                self.island = self.tabs.iter().find(|t| t.playing && !self.visible(t.id)).map(|t| t.id);
            }
            if let Some(i) = self.index(id).filter(|i| self.tabs[*i].view.is_none() && !self.tabs[*i].url.is_empty()) {
                self.create_view(i);
            }
        }
    }

    /// Ставит рядом с текущей вкладкой другую: выбранную, последнюю открытую или пустую.
    fn open_split(&mut self, other: Option<TabId>) {
        let recent = || self.tabs.iter().filter(|t| t.id != self.active && !t.url.is_empty()).max_by_key(|t| t.seen).map(|t| t.id);
        let known = other.filter(|id| *id != self.active && self.index(*id).is_some()).or_else(recent);
        let left = self.active;
        let right = known.unwrap_or_else(|| self.add_tab(String::new(), String::new()));
        self.split = Some(Split { left, right, ratio: 0.5 });
        self.fold_island();
        // Без второй страницы сразу предлагаем её открыть.
        self.select(if known.is_some() { left } else { right });
    }

    fn close_split(&mut self) {
        self.split = None;
        self.select(self.active);
    }

    /// Пользователь щёлкнул по второй странице.
    fn focus_pane(&mut self, id: TabId) {
        if id != self.active && self.visible(id) && self.panel.is_none() {
            if let Some(tab) = self.tab_mut(self.active) {
                tab.seen = Instant::now();
            }
            self.active = id;
            self.sync();
        }
    }

    /// Отступ слева и ширина каждой из двух страниц.
    fn panes(&self, ratio: f64) -> [(f64, f64); 2] {
        let f = self.frame();
        let width = self.window.inner_size().to_logical::<f64>(self.window.scale_factor()).width;
        let from = f.left.max(f.edge);
        let all = (width - from - f.edge - f.ai - GAP).max(2.0);
        let left = (all * ratio).round();
        [(from, left), (from + left + GAP, all - left)]
    }

    fn pane_bounds(&self, id: TabId) -> Rect {
        let Some(split) = self.pair().filter(|_| !self.fullscreen) else { return self.page_bounds() };
        let (left, width) = self.panes(split.ratio)[(split.right == id) as usize];
        let f = self.frame();
        let window = self.window.inner_size().to_logical::<f64>(self.window.scale_factor()).width;
        // Над страницей остаётся полоска: ею интерфейс отмечает текущую.
        inset(&self.window, f.top + 3.0, left, window - left - width, f.edge + f.dock)
    }

    // ---------- эквалайзер ----------

    /// Чей звук меняем: текущей страницы, а если она молчит, той, что играет.
    fn mix_target(&self) -> Option<TabId> {
        if !self.mixer {
            return None;
        }
        let sounding = |id: &TabId| self.tabs.iter().any(|t| t.id == *id && t.view.is_some() && t.playing);
        let pair = self.pair().map(|s| if s.left == self.active { s.right } else { s.left });
        [Some(self.active), pair, self.island].into_iter().flatten().find(sounding).or(self.current().filter(|t| t.view.is_some()).map(|t| t.id))
    }

    fn apply_mix(&self, id: TabId) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return };
        let watch = self.mix_watch == Some(id);
        let Some(view) = &tab.view else { return };
        if let Ok(mix) = serde_json::to_string(&tab.mix.clone().unwrap_or_default()) {
            let _ = view.evaluate_script(&format!(
                "{}\ndocument[Symbol.for('iskra.mixer')]?.set({mix}, {watch})",
                include_str!("mixer.js")
            ));
        }
    }

    /// Показания просим только у вкладки, которая сейчас в эквалайзере.
    fn update_mixer(&mut self) {
        let target = self.mix_target();
        if target != self.mix_watch {
            let old = std::mem::replace(&mut self.mix_watch, target);
            for id in [old, target].into_iter().flatten() {
                self.apply_mix(id);
            }
        }
    }

    /// Какие ручки должны быть у сайта: свои, если выбраны, иначе общие.
    fn mix_for(&self, host: &str) -> Mix {
        self.store.data.own_mixes.get(host).unwrap_or(&self.store.data.last_mix).clone()
    }

    fn restore_mix(&mut self, id: TabId) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return };
        let mix = self.mix_for(&address::host(&tab.url));
        let needed = mix.on || self.mix_watch == Some(id);
        if let Some(tab) = self.tab_mut(id) {
            (tab.mix, tab.mix_stale) = (Some(mix), false);
        }
        if needed {
            self.apply_mix(id);
        }
    }

    /// Запоминает ручки: для всех сайтов или только для этого, если у него свои.
    fn keep_mix(&mut self, id: TabId, mix: Mix) {
        let Some(host) = self.tabs.iter().find(|t| t.id == id).map(|t| address::host(&t.url)) else { return };
        if let Some(tab) = self.tab_mut(id) {
            tab.mix = Some(mix.clone());
        }
        self.apply_mix(id);
        // Громкость относится к вкладке: тихая музыка не должна приглушить всё остальное.
        match self.store.data.own_mixes.get_mut(&host) {
            Some(own) => *own = Mix { volume: if mix.volume < 0.05 { 1.0 } else { mix.volume }, ..mix },
            None => self.store.data.last_mix = Mix { volume: 1.0, ..mix },
        }
        self.store.save();
        self.spread_mix(id);
    }

    /// Остальные вкладки получают новые ручки чуть позже, а спящие, когда их откроют.
    fn spread_mix(&mut self, except: TabId) {
        let ids: Vec<(TabId, Mix)> = self.tabs.iter().filter(|t| t.id != except).map(|t| (t.id, self.mix_for(&address::host(&t.url)))).collect();
        for (id, mix) in ids {
            let Some(tab) = self.tab_mut(id) else { continue };
            let volume = tab.mix.as_ref().map_or(1.0, |m| m.volume);
            tab.mix = Some(Mix { volume, ..mix });
            tab.mix_stale = true;
        }
        self.mix_at = Some(Instant::now() + Duration::from_millis(400));
    }

    fn mix_scope(&mut self, id: TabId, everywhere: bool) {
        let Some((host, mix)) = self.tabs.iter().find(|t| t.id == id).map(|t| (address::host(&t.url), t.mix.clone().unwrap_or_default())) else { return };
        if host.is_empty() {
            return;
        }
        if everywhere {
            self.store.data.own_mixes.remove(&host);
        } else {
            self.store.data.own_mixes.insert(host, mix.clone());
        }
        self.keep_mix(id, mix);
        self.sync();
    }

    /// Раздаёт отложенные ручки вкладкам, которые не спят.
    fn flush_mix(&mut self) {
        let ready: Vec<TabId> = self.tabs.iter().filter(|t| t.mix_stale && t.view.is_some() && !t.frozen && !t.loading).map(|t| t.id).collect();
        for id in ready {
            self.apply_mix(id);
            if let Some(tab) = self.tab_mut(id) {
                tab.mix_stale = false;
            }
        }
    }

    fn run(&self, id: TabId, script: &str) {
        if let Some(view) = self.tabs.iter().find(|t| t.id == id).and_then(|t| t.view.as_ref()) {
            let _ = view.evaluate_script(script);
        }
    }

    // ---------- вопросы ИИ о тексте и файлы страницы ----------

    /// Просит у страницы выделенный текст.
    fn pick_text(&mut self, kind: &str) {
        let Some(id) = self.current().filter(|t| t.view.is_some()).map(|t| t.id) else {
            return self.notice("Сначала открой страницу");
        };
        self.pick = Some((id, kind.into(), Instant::now() + Duration::from_secs(5)));
        self.run(id, &include_str!("pick.js").replace("__WHOLE__", if kind == "retell" { "true" } else { "false" }));
    }

    fn ask_about(&mut self, kind: &str, text: &str) {
        let text: String = text.trim().chars().take(12000).collect();
        if text.is_empty() {
            return self.notice("Сначала выдели текст на странице");
        }
        let settings = &self.store.data.settings;
        let task = match kind {
            "retell" => "Перескажи коротко, самое главное".to_string(),
            "translate" => format!("Переведи на {} язык", network::language(&settings.language)),
            _ => "Объясни простыми словами".to_string(),
        };
        let question = format!("{task}:\n\n{text}");
        let chat = address::ask(None, &settings.ai);
        let url = address::ask(Some(&question), &settings.ai);
        if url != chat && url.len() < 7000 {
            return self.open_ai(Some(&question));
        }
        // Длинный текст в адрес не помещается, а некоторые чаты его и не принимают.
        self.paste = Some(question);
        let open = self.ai.as_ref().and_then(|v| v.url().ok()).is_some_and(|u| address::host(&u) == address::host(&chat));
        if open {
            self.paste_question();
        } else {
            self.open_ai(None);
        }
    }

    fn paste_question(&mut self) {
        if let (Some(view), Some(Ok(text))) = (&self.ai, self.paste.take().map(|t| serde_json::to_string(&t))) {
            let _ = view.focus();
            let _ = view.evaluate_script(&include_str!("paste.js").replace("__TEXT__", &text));
        }
    }

    fn grab(&mut self, id: TabId, url: &str) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return };
        let Some(view) = &tab.view else { return };
        if let Some(address) = grab::address(url) {
            let proxy = self.proxy.clone();
            native::grab(view, &address, &tab.url, move || {
                drop(proxy.send_event(Msg::Notice("Сайт не отдал этот файл".into())))
            });
        } else if url.starts_with("data:image/") {
            if let Ok(url) = serde_json::to_string(url) {
                let _ = view.evaluate_script(&format!(
                    "(() => {{ const a = document.createElement('a'); a.href = {url}; a.download = 'картинка'; a.click(); }})()"
                ));
            }
        }
    }

    // ---------- VPN ----------

    /// Открывает невидимую страницу Cloudflare: она идёт тем же путём, что и обычные сайты.
    fn check_net(&mut self) {
        let (token, proxy) = (new_token(), self.proxy.clone());
        let script = format!(
            "addEventListener('DOMContentLoaded', () => {{ const c = (window.chrome && chrome.webview) || webkit.messageHandlers.ipc; c.postMessage('{token}' + (document.body ? document.body.innerText.slice(0, 2000) : '')); }})"
        );
        let builder = WebViewBuilder::new_with_web_context(&mut self.context)
            .with_bounds(inset(&self.window, 0.0, 0.0, 1e6, 1e6))
            .with_visible(false)
            .with_focused(false)
            .with_url(network::TRACE)
            .with_initialization_script_for_main_only(script, true)
            .with_ipc_handler(move |request| {
                if let Some(text) = request.body().strip_prefix(token.as_str()) {
                    drop(proxy.send_event(Msg::Trace(text.into())));
                }
            });
        let made = build(
            builder,
            &self.window,
            #[cfg(target_os = "linux")]
            &self.fixed,
        );
        self.net = Net { state: if made.is_ok() { "checking" } else { "fail" }, ..Default::default() };
        self.probe = made.ok();
        self.probe_at = self.probe.as_ref().map(|_| Instant::now() + Duration::from_secs(20));
        self.sync();
    }

    fn net_answer(&mut self, text: &str) {
        if self.probe.take().is_none() {
            return;
        }
        self.probe_at = None;
        self.net = match network::trace(text) {
            Some((country, warp)) => Net { state: "ok", country, warp },
            None => Net { state: "fail", ..Default::default() },
        };
        self.sync();
    }

    // ---------- Discord ----------

    /// Что показать в статусе. Приватное окно молчит всегда.
    fn now_playing(&self) -> Option<discord::Song> {
        if !self.store.data.settings.discord || self.place.private {
            return None;
        }
        let song = |tab: &Tab| {
            let service = discord::service(&address::host(&tab.url)).filter(|_| tab.playing && !tab.live)?;
            // Во «ВКонтакте» играют и видео, их не показываем.
            if tab.video && service == "VK Музыка" {
                return None;
            }
            let Track { title, artist, art } = &tab.track;
            // Сайт не назвал трек: берём заголовок вкладки.
            let title = if title.is_empty() { &tab.title } else { title };
            if title.is_empty() {
                return None;
            }
            Some(discord::Song { title: title.clone(), artist: artist.clone(), art: art.clone(), service, time: tab.clock })
        };
        self.current().and_then(song).or_else(|| self.tabs.iter().find_map(song))
    }

    fn tell_discord(&mut self) {
        let song = self.now_playing();
        if song == self.song {
            return;
        }
        if self.discord.is_none() {
            let app = discord::app();
            if song.is_none() || app.is_empty() {
                return;
            }
            let proxy = self.proxy.clone();
            self.discord = Some(discord::start(app, move |s| drop(proxy.send_event(Msg::Discord(s)))));
        }
        if let Some(line) = &self.discord {
            let _ = line.send(song.clone());
        }
        self.song = song;
        self.sync();
    }

    /// Строка в настройках: почему статус есть или почему его нет.
    fn discord_note(&self) -> String {
        if !self.store.data.settings.discord {
            return String::new();
        }
        if let Some(song) = &self.song {
            return match &self.discord_state {
                None | Some(discord::State::Hidden) => "Передаю трек в Discord…".into(),
                Some(discord::State::Shown) => format!("Discord принял: {} · {}", song.title, song.service),
                Some(discord::State::Absent) => "Программа Discord не отвечает. Открой её на этом компьютере, обычным запуском, без прав администратора".into(),
                Some(discord::State::Refused(text)) => format!("Discord отказал: {text}"),
            };
        }
        match self.tabs.iter().find(|t| t.playing) {
            Some(tab) if discord::service(&address::host(&tab.url)).is_none() => {
                format!("Сейчас играет {}, а в статус попадают только музыкальные сайты", address::host(&tab.url))
            }
            Some(tab) => format!("{} играет, но это видео или эфир, их в статусе нет", address::host(&tab.url)),
            None => "Жду музыку: сейчас ни одна вкладка не играет".into(),
        }
    }

    // ---------- обновление ----------

    fn check_update(&mut self, asked: bool) {
        if matches!(self.fresh.state, "checking" | "loading" | "ready") {
            return;
        }
        self.fresh.state = "checking";
        let (dir, proxy) = (self.place.root.join("update"), self.proxy.clone());
        std::thread::spawn(move || drop(proxy.send_event(Msg::Update(update::check(&dir), asked))));
        self.sync();
    }

    /// Скачивает и ставит найденную версию. Окно в это время работает как обычно.
    fn install_update(&mut self, archive: Option<Vec<u8>>) {
        if matches!(self.fresh.state, "loading" | "ready") {
            return;
        }
        let found = self.fresh.found.clone();
        if archive.is_none() && found.is_none() {
            return;
        }
        self.fresh.state = "loading";
        let (dir, proxy) = (self.place.root.join("update"), self.proxy.clone());
        std::thread::spawn(move || {
            let bytes = archive.map_or_else(|| update::fetch(&dir, found.as_ref().unwrap()), Ok);
            let result = bytes.map_err(String::from).and_then(|b| update::install(&b));
            drop(proxy.send_event(Msg::Installed(result)));
        });
        self.sync();
    }

    // ---------- профили ----------

    fn relaunch(&self) -> bool {
        // Новый экземпляр должен стартовать, когда этот уже освободит данные.
        std::env::set_var("ISKRA_WAIT", "1");
        self.place.launch(self.place.id, self.place.private, &[])
    }

    fn profiles_changed(&mut self) {
        self.profiles = profiles::list(&self.place.root);
        self.sync();
    }

    /// Меню «Ещё» и меню профиля.
    fn more_menu(&mut self) {
        use MenuItem::*;
        let item = |id, text: &str| Item(id, text.into());
        let page = self.current().is_some_and(|t| t.view.is_some());
        let mut items = vec![];
        if self.pair().is_some() {
            items.extend([item(1, "Оставить одну страницу\tF8"), item(2, "Поменять страницы местами")]);
        } else {
            items.push(item(1, "Две страницы рядом\tF8"));
        }
        items.push(item(3, "Эквалайзер"));
        if page {
            items.push(item(4, "Картинки и видео страницы"));
            let ask = QUESTIONS.iter().enumerate().map(|(i, q)| Item(20 + i as u32, q.0.into())).collect();
            items.push(Sub("Спросить ИИ о выделенном".into(), ask));
        }
        items.extend([
            Line,
            item(5, "Закладки\tCtrl+B"),
            item(6, "История\tCtrl+H"),
            item(7, "Загрузки\tCtrl+J"),
            item(8, "Пароли"),
            item(9, "Команды\tCtrl+E"),
            item(10, "Диспетчер задач\tShift+Esc"),
            item(13, "Настройки"),
            Line,
            item(11, "Приватное окно\tCtrl+Shift+N"),
            item(12, "Профили"),
        ]);
        match native::menu(&self.window, &items) {
            Some(1) => self.key("split"),
            Some(2) => {
                if let Some(s) = &mut self.split {
                    (s.left, s.right, s.ratio) = (s.right, s.left, 1.0 - s.ratio);
                }
                self.layout();
                self.sync();
            }
            Some(3) => self.key("mixer"),
            Some(n @ (4..=10 | 12)) => {
                let name = ["files", "bookmarks", "history", "downloads", "logins", "commands", "tasks", "", "profiles"][n as usize - 4];
                if self.panel.as_deref() != Some(name) {
                    self.key(name);
                }
            }
            Some(11) => self.key("private"),
            Some(13) => {
                if self.panel.as_deref() != Some("settings") {
                    self.key("settings");
                }
            }
            Some(n @ 20..=22) => self.pick_text(QUESTIONS[n as usize - 20].1),
            _ => {}
        }
    }

    // ---------- страницы ----------

    fn create_view(&mut self, index: usize) {
        let (id, url) = (self.tabs[index].id, self.tabs[index].url.clone());
        let before = Instant::now();
        match self.open_page(id, &url) {
            Ok(view) => {
                let (blocked, crashed) = (self.proxy.clone(), self.proxy.clone());
                native::block_ads(&view, self.tabs[index].blocking.clone(), move || {
                    drop(blocked.send_event(Msg::Blocked(id)))
                });
                native::on_crash(&view, move |c| drop(crashed.send_event(Msg::Crashed(id, c))));
                let heard = self.proxy.clone();
                native::on_audio(&view, move |on| drop(heard.send_event(Msg::Audio(id, on))));
                native::offer_passwords(&view, self.store.data.settings.save_passwords && !self.place.private);
                let zoom = self.proxy.clone();
                native::on_zoom(&view, move |factor| drop(zoom.send_event(Msg::Zoom(id, factor))));
                let focus = self.proxy.clone();
                native::on_focus(&view, move || drop(focus.send_event(Msg::Key(id, "focus".into()))));
                let picked = self.proxy.clone();
                native::on_page_menu(&view, move |what| drop(picked.send_event(Msg::Picked(id, what))));
                self.open_ms = before.elapsed().as_millis() as u64;
                let tab = &mut self.tabs[index];
                tab.view = Some(view);
                (tab.zoom, tab.dark) = (1.0, (false, false));
                tab.loading = true;
                tab.shown = true;
                (tab.asleep, tab.frozen, tab.dirty, tab.call) = (false, false, false, false);
                tab.playing = false;
                tab.downloads = 0;
                self.update_blocking(id);
            }
            Err(error) => self.notice(&format!("Не удалось открыть вкладку: {error}")),
        }
    }

    /// WebView для чужой страницы: вкладки или панели ИИ.
    fn open_page(&mut self, id: TabId, url: &str) -> wry::Result<WebView> {
        let bounds = if id == AI { self.ai_bounds() } else { self.pane_bounds(id) };
        let token = new_token();
        let send = |proxy: &EventLoopProxy<Msg>| {
            let proxy = proxy.clone();
            move |msg| drop(proxy.send_event(msg))
        };
        let (on_key, on_load, on_title, on_window, on_start, on_done) = (
            send(&self.proxy),
            send(&self.proxy),
            send(&self.proxy),
            send(&self.proxy),
            send(&self.proxy),
            send(&self.proxy),
        );

        // Решает сама страница: в одной вкладке открывают разные сайты.
        let settings = &self.store.data.settings;
        let allowed = serde_json::to_string(&settings.allowed_sites).unwrap_or_else(|_| "[]".into());
        let ads = format!("({} && !{allowed}.includes(location.hostname.replace(/^www\\./, '')))", settings.block_ads);
        let agent = network::user_agent(&self.store.data.settings.agent, &wry::webview_version().unwrap_or_default());
        let light = if settings.mode == "max" { "false" } else { "true" };
        let mut builder = WebViewBuilder::new_with_web_context(&mut self.context);
        // Панели ИИ подмена не нужна, там она только мешает войти.
        if let Some(agent) = agent.filter(|_| id != AI) {
            builder = builder.with_user_agent(agent);
        }
        let builder = builder
            .with_bounds(bounds)
            // Иначе вторая страница рядом забрала бы клавиатуру у текущей.
            .with_focused(id == self.active || id == AI)
            .with_url(url)
            .with_devtools(true)
            .with_hotkeys_zoom(true)
            .with_back_forward_navigation_gestures(true)
            .with_initialization_script_for_main_only(
                include_str!("inject.js")
                    .replace("__SOUND__", include_str!("sound.js"))
                    .replace("__PARTS__", concat!(include_str!("youtube.js"), "\n", include_str!("hide.js"), "\n", include_str!("dark.js"), "\n", include_str!("login.js")))
                    .replace("__FILL__", if id != AI && self.store.data.settings.fill_passwords { "true" } else { "false" })
                    .replace("__ADS__", &ads)
                    .replace("__TOKEN__", &token)
                    .replace("__LIGHT__", include_str!("light.js"))
                    .replace("__LIGHT_VIDEO__", light),
                true,
            )
            .with_initialization_script_for_main_only(
                include_str!("frame.js")
                    .replace("__SOUND__", include_str!("sound.js"))
                    .replace("__MIXER__", include_str!("mixer.js"))
                    .replace("__YOUTUBE__", include_str!("youtube.js"))
                    .replace("__LIGHT__", include_str!("light.js"))
                    .replace("__ADS__", &ads)
                    .replace("__LIGHT_VIDEO__", light),
                false,
            )
            .with_ipc_handler(move |request| {
                if let Some(what) = request.body().strip_prefix(token.as_str()) {
                    on_key(Msg::Key(id, what.to_string()));
                }
            })
            .with_on_page_load_handler(move |event, url| on_load(Msg::Load(id, event, url)))
            .with_document_title_changed_handler(move |title| on_title(Msg::Title(id, title)))
            .with_new_window_req_handler(move |url, features| {
                // Окна с заданным размером (например, вход через Google) открываем как окна:
                // им нужна связь со страницей, которая их вызвала.
                if features.size.is_some() || !url.starts_with("http") {
                    return NewWindowResponse::Allow;
                }
                on_window(Msg::OpenTab(url));
                NewWindowResponse::Deny
            })
            .with_download_started_handler(move |url, path| {
                if !path.is_absolute() {
                    let name = file_name(Some(path.clone()), &url);
                    *path = dirs::download_dir().unwrap_or_else(std::env::temp_dir).join(name);
                }
                on_start(Msg::DownloadStarted(id, url.clone(), path.clone()));
                on_start(Msg::Notice(format!("Скачивается: {}", file_name(Some(path.clone()), &url))));
                true
            })
            .with_download_completed_handler(move |url, path, ok| {
                on_done(Msg::DownloadDone(id, url.clone(), path.clone(), ok));
                let name = file_name(path, &url);
                on_done(Msg::Notice(if ok {
                    format!("Скачано: {name}")
                } else {
                    format!("Не удалось скачать: {name}")
                }));
            });

        let view = build(
            builder,
            &self.window,
            #[cfg(target_os = "linux")]
            &self.fixed,
        )?;
        let proxy = self.proxy.clone();
        native::on_shortcut(&view, move |what| drop(proxy.send_event(Msg::Key(id, what))));
        let proxy = self.proxy.clone();
        native::on_progress(&view, move |path, got, all| drop(proxy.send_event(Msg::DownloadProgress(path, got, all))));
        Ok(view)
    }

    // ---------- экономия ----------

    fn game(&self) -> bool {
        let settings = &self.store.data.settings;
        settings.mode == "game" || (settings.auto_game && self.cover != Cover::None)
    }

    /// Окно свёрнуто или закрыто игрой: рисовать не для кого.
    fn out_of_sight(&self) -> bool {
        self.minimized || (self.cover == Cover::OverUs && self.store.data.settings.auto_game)
    }

    fn set_cover(&mut self, cover: Cover) {
        if cover == self.cover {
            return;
        }
        let before = self.game();
        self.cover = cover;
        if before != self.game() {
            native::lower_priority(&self.ui, self.game());
        }
        self.layout();
        self.sync();
    }

    /// Замораживает и выгружает вкладки по правилам из policy.rs.
    fn save_resources(&mut self) {
        let settings = &self.store.data.settings;
        let mut limits = policy::limits(&settings.mode, self.game(), settings.sleep_minutes);
        // Только для проверки: ждать 15 минут в тестах незачем.
        if let Some(secs) = std::env::var("ISKRA_SLEEP_SECS").ok().and_then(|s| s.parse().ok()) {
            limits.unload = Some(Duration::from_secs(secs));
        }
        let hidden_window = self.hidden_since.map(|t| t.elapsed());
        let candidates: Vec<Candidate> = self
            .tabs
            .iter()
            .filter(|t| t.view.is_some() && !t.shown)
            .map(|t| {
                let view = t.view.as_ref().unwrap();
                let free = !t.loading
                    && !t.call
                    && t.downloads == 0
                    && !t.playing
                    && !settings.keep_awake.contains(&address::host(&t.url))
                    && (t.frozen || !native::is_playing(view));
                let current = self.visible(t.id);
                Candidate {
                    id: t.id,
                    hidden: if current { hidden_window.unwrap_or_default() } else { t.seen.elapsed() },
                    frozen: t.frozen,
                    can_freeze: free,
                    // Текущую вкладку свёрнутого окна не выгружаем: к ней сейчас вернутся.
                    can_unload: free && !t.dirty && !current,
                }
            })
            .collect();
        let load = if candidates.is_empty() { 0 } else { metrics::memory_load() };
        let (actions, next) = policy::decide(&limits, load, &candidates);
        for action in actions {
            match action {
                Action::Freeze(id) => {
                    let proxy = self.proxy.clone();
                    if let Some(view) = self.tab_mut(id).and_then(|t| t.view.as_ref()) {
                        native::freeze(view, move |ok| drop(proxy.send_event(Msg::Frozen(id, ok))));
                    }
                }
                Action::Unload(id) => self.unload(id),
            }
        }
        // Не чаще раза в секунду, даже если правила просят «сейчас».
        self.policy_at = next.map(|d| Instant::now() + d.max(Duration::from_secs(1)));
    }

    fn unload(&mut self, id: TabId) {
        if let Some(tab) = self.tab_mut(id) {
            if tab.view.take().is_some() {
                (tab.asleep, tab.frozen, tab.loading, tab.shown) = (true, false, false, false);
                tab.playing = false;
                self.drop_island(id);
                self.sync();
            }
        }
    }

    /// Ближайший будильник. `None`: спим до события, процессор не нужен.
    fn deadline(&self) -> Option<Instant> {
        let monitor = self.monitor.as_ref().and_then(|m| m.next);
        let island = self.island_open.as_ref().and_then(|o| o.next);
        [self.policy_at, self.save_at, self.cover_at, self.audio_at, self.probe_at, self.update_at, self.mix_at, monitor, island].into_iter().flatten().min()
    }

    /// Вызывается один раз после пачки событий, сколько бы их ни пришло.
    fn settle(&mut self) {
        let now = Instant::now();
        let due = |at: Option<Instant>| at.is_some_and(|t| t <= now);
        if due(self.cover_at) {
            self.cover_at = None;
            let cover = native::fullscreen_app(&self.window);
            self.set_cover(cover);
        }
        if due(self.mix_at) {
            self.mix_at = None;
            self.flush_mix();
        }
        if due(self.update_at) {
            self.update_at = Some(now + Duration::from_secs(12 * 3600));
            if self.store.data.settings.auto_update && !self.place.private {
                self.check_update(false);
            }
        }
        if due(self.probe_at) {
            self.net_answer("");
        }
        if due(self.audio_at) {
            self.check_audio();
        }
        if self.island_open.as_ref().is_some_and(|o| due(o.next)) {
            self.step_island();
        }
        if due(self.policy_at) {
            self.save_resources();
        }
        if self.store.has_changes() && self.save_at.is_none() {
            self.save_at = Some(now + Duration::from_secs(2));
        }
        if due(self.save_at) {
            self.save_at = None;
            self.save_session();
            self.store.flush();
        }
        if self.monitor.as_ref().is_some_and(|m| due(m.next)) {
            self.ask_processes();
        }
        self.update_mixer();
        self.tell_discord();
        self.refresh_ui();
    }

    // ---------- диспетчер задач ----------

    fn ask_processes(&mut self) {
        if let Some(monitor) = &mut self.monitor {
            // Следующий запрос назначим, когда придёт ответ.
            monitor.next = None;
            let proxy = self.proxy.clone();
            native::processes(&self.ui, move |list| drop(proxy.send_event(Msg::Processes(list))));
        }
    }

    fn show_processes(&mut self, list: Vec<Process>) {
        let hidden = self.out_of_sight();
        let Some(monitor) = &mut self.monitor else { return };
        let seconds = monitor.at.elapsed().as_secs_f64().max(0.001);
        monitor.at = Instant::now();
        monitor.next = (!hidden).then(|| Instant::now() + Duration::from_secs(1));
        let gpu = monitor.gpu.as_mut().map(|g| g.read()).unwrap_or_default();
        let mut previous = HashMap::new();
        let mut measure = |pid: u32| {
            let usage = metrics::usage(pid).unwrap_or_default();
            previous.insert(pid, usage.cpu);
            let spent = monitor.previous.get(&pid).map_or(0, |old| usage.cpu.saturating_sub(*old));
            Load {
                memory: usage.memory,
                cpu: spent as f64 / 1e4 / seconds / metrics::cores(),
                gpu: gpu.get(&pid).copied().unwrap_or(0.0),
            }
        };

        let own = measure(std::process::id());
        let mut total = own;
        let mut other: Vec<(String, Load)> = vec![("Оболочка на Rust".into(), own)];
        let mut tabs: HashMap<TabId, Load> = HashMap::new();
        let mut frames: HashMap<u32, TabId> = HashMap::new();
        for tab in &self.tabs {
            if let Some(view) = &tab.view {
                frames.insert(native::frame_id(view), tab.id);
            }
        }
        frames.insert(native::frame_id(&self.ui), UI);
        if let Some(view) = &self.ai {
            frames.insert(native::frame_id(view), AI);
        }
        let count = list.len() + 1;
        for process in list {
            let load = measure(process.pid);
            total.add(load, 1.0);
            // Процесс может обслуживать несколько вкладок, тогда делим его поровну.
            let owners: Vec<TabId> = process.frames.iter().filter_map(|f| frames.get(f).copied()).collect();
            for owner in &owners {
                let share = 1.0 / owners.len() as f64;
                match *owner {
                    UI => add_named(&mut other, "Интерфейс", load, share),
                    AI => add_named(&mut other, "Панель ИИ", load, share),
                    id => tabs.entry(id).or_default().add(load, share),
                }
            }
            if owners.is_empty() {
                add_named(&mut other, process.kind, load, 1.0);
            }
        }
        monitor.previous = previous;
        let keep = &self.store.data.settings.keep_awake;
        let report = Tasks {
            total,
            count,
            system: metrics::memory_load(),
            gpu: monitor.gpu.is_some(),
            startup: self.ready_ms,
            open_ms: self.open_ms,
            about: format!(
                "Qenix {}, движок {}, ядер {}",
                env!("CARGO_PKG_VERSION"),
                wry::webview_version().unwrap_or_default(),
                metrics::cores()
            ),
            tabs: self
                .tabs
                .iter()
                .filter(|t| !t.url.is_empty())
                .map(|t| TaskRow {
                    id: t.id,
                    state: if t.view.is_none() {
                        "выгружена"
                    } else if t.dirty && !t.shown && !self.visible(t.id) {
                        "набран текст"
                    } else if t.frozen {
                        "заморожена"
                    } else if t.call {
                        "звонок"
                    } else if t.downloads > 0 {
                        "скачивает"
                    } else if t.shown || self.visible(t.id) {
                        "открыта"
                    } else {
                        "в фоне"
                    },
                    keep: keep.contains(&address::host(&t.url)),
                    load: tabs.get(&t.id).copied().unwrap_or_default(),
                })
                .collect(),
            other,
        };
        self.call_ui("setTasks", &report);
    }

    // ---------- группы ----------

    /// Вкладки группы стоят рядом, пустые группы исчезают.
    fn regroup(&mut self) {
        let mut rest = std::mem::take(&mut self.tabs);
        while !rest.is_empty() {
            let first = rest.remove(0);
            let group = first.group;
            self.tabs.push(first);
            if group.is_some() {
                let (same, other): (Vec<Tab>, Vec<Tab>) = rest.into_iter().partition(|t| t.group == group);
                self.tabs.extend(same);
                rest = other;
            }
        }
        // Слева маленькие группы, за ними остальные группы, закреплённые вкладки и обычные.
        // Порядок внутри не меняется.
        let small: Vec<u32> = self.store.data.groups.iter().filter(|g| g.pinned).map(|g| g.id).collect();
        self.tabs.sort_by_key(|t| match t.group {
            Some(g) if small.contains(&g) => 0,
            Some(_) => 1,
            None if t.pinned => 2,
            None => 3,
        });
        let tabs = &self.tabs;
        self.store.data.groups.retain(|g| tabs.iter().any(|t| t.group == Some(g.id)));
    }

    fn set_group(&mut self, ids: &[TabId], group: Option<u32>) {
        for tab in self.tabs.iter_mut().filter(|t| ids.contains(&t.id)) {
            tab.group = group;
            tab.pinned &= group.is_none();
        }
        self.regroup();
        self.store.save();
        self.sync();
    }

    fn toggle_pin(&mut self, id: TabId) {
        if let Some(tab) = self.tab_mut(id) {
            if tab.url.is_empty() {
                return self.notice("Сначала открой на вкладке сайт");
            }
            tab.pinned = !tab.pinned;
            tab.group = None;
        }
        self.regroup();
        self.store.save();
        self.sync();
    }

    fn toggle_group_pin(&mut self, id: u32) {
        if let Some(group) = self.store.data.groups.iter_mut().find(|g| g.id == id) {
            group.pinned = !group.pinned;
        }
        self.regroup();
        self.store.save();
        self.sync();
    }

    /// Закреплена сама или вместе с группой: «Закрыть остальные» её не трогает.
    fn is_kept(&self, tab: &Tab) -> bool {
        tab.pinned || self.store.data.groups.iter().any(|g| g.pinned && Some(g.id) == tab.group)
    }

    /// Закрывает вкладку по крестику, колёсику или Ctrl+W.
    fn close_by_hand(&mut self, id: TabId) {
        if self.tabs.iter().any(|t| t.id == id && t.pinned) {
            return self.notice("Вкладка закреплена. Закрыть или открепить её можно правой кнопкой");
        }
        self.close(id);
    }

    fn new_group(&mut self, ids: &[TabId], name: String) {
        let groups = &mut self.store.data.groups;
        let id = groups.iter().map(|g| g.id).max().unwrap_or(0) + 1;
        // Берём цвет, которого ещё нет.
        let color = (0..COLORS.len() as u8).find(|c| groups.iter().all(|g| g.color != *c)).unwrap_or(id as u8 % COLORS.len() as u8);
        let ask = name.is_empty();
        groups.push(Group { id, name, color, collapsed: false, pinned: false });
        self.set_group(ids, Some(id));
        if ask {
            self.want_name = Some(id);
        }
    }

    fn toggle_group(&mut self, id: u32) {
        let Some(group) = self.store.data.groups.iter_mut().find(|g| g.id == id) else { return };
        group.collapsed = !group.collapsed;
        let collapsed = group.collapsed;
        self.store.save();
        if collapsed && self.current().is_some_and(|t| t.group == Some(id)) {
            // Текущая вкладка спряталась, показываем обычную.
            match self.neighbour(self.index(self.active).unwrap_or(0), None) {
                Some(next) => self.select(next),
                None => self.new_tab(),
            }
        }
        self.sync();
    }

    fn tab_menu(&mut self, id: TabId) {
        use MenuItem::*;
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return };
        let (url, group, host, pinned) = (tab.url.clone(), tab.group, address::host(&tab.url), tab.pinned);
        let mut into = vec![Item(1, "Новая группа".into())];
        into.extend(self.store.data.groups.iter().filter(|g| Some(g.id) != group).map(|g| Item(1000 + g.id, group_name(g))));
        let mut items = vec![];
        if !url.is_empty() {
            let awake = self.store.data.settings.keep_awake.contains(&host);
            items.extend([
                Item(10, if pinned { "Открепить" } else { "Закрепить" }.into()),
                Item(2, "Дублировать".into()),
                Item(3, if awake { "Разрешить усыплять сайт" } else { "Не усыплять сайт" }.into()),
                Line,
            ]);
        }
        if id != self.active || self.pair().is_none() {
            items.push(Item(9, "Открыть рядом".into()));
        }
        items.push(Sub("Добавить в группу".into(), into));
        if group.is_some() {
            items.push(Item(4, "Убрать из группы".into()));
        }
        if self.tabs.iter().filter(|t| !host.is_empty() && address::host(&t.url) == host).count() > 1 {
            items.push(Item(5, format!("Собрать в группу все {host}")));
        }
        items.extend([Line, Item(6, "Закрыть".into()), Item(7, "Закрыть остальные".into()), Item(8, "Закрыть справа".into())]);
        let Some(chosen) = native::menu(&self.window, &items) else { return };
        match chosen {
            1 => self.new_group(&[id], String::new()),
            2 => self.open_tab(url),
            3 => self.ui_command(UiCommand::KeepAwake { id }),
            4 => self.set_group(&[id], None),
            5 => self.group_site(&host),
            6 => self.close(id),
            7 => {
                self.select(id);
                let gone: Vec<TabId> = self.tabs.iter().filter(|t| t.id != id && !self.is_kept(t)).map(|t| t.id).collect();
                self.close_where(|t| gone.contains(&t.id));
            }
            8 => {
                let from = self.index(id).unwrap_or(usize::MAX);
                let right: Vec<TabId> = self.tabs.iter().skip(from + 1).filter(|t| !self.is_kept(t)).map(|t| t.id).collect();
                if right.contains(&self.active) {
                    self.select(id);
                }
                self.close_where(|t| right.contains(&t.id));
            }
            9 => self.open_split(Some(id)),
            10 => self.toggle_pin(id),
            other => self.set_group(&[id], Some(other - 1000)),
        }
    }

    fn group_menu(&mut self, id: u32) {
        use MenuItem::*;
        let colors = COLORS.iter().enumerate().map(|(i, c)| Item(100 + i as u32, c.to_string())).collect();
        let pinned = self.store.data.groups.iter().any(|g| g.id == id && g.pinned);
        let items = [
            Item(1, "Переименовать".into()),
            Item(4, if pinned { "Открепить группу" } else { "Закрепить и уменьшить" }.into()),
            Sub("Цвет".into(), colors),
            Line,
            Item(2, "Разгруппировать".into()),
            Item(3, "Закрыть группу".into()),
        ];
        let members: Vec<TabId> = self.tabs.iter().filter(|t| t.group == Some(id)).map(|t| t.id).collect();
        match native::menu(&self.window, &items) {
            Some(1) => self.want_name = Some(id),
            Some(2) => self.set_group(&members, None),
            Some(4) => self.toggle_group_pin(id),
            Some(3) => {
                if members.contains(&self.active) {
                    match self.neighbour(self.index(self.active).unwrap_or(0), None) {
                        Some(next) => self.select(next),
                        None => self.new_tab(),
                    }
                }
                self.close_where(|t| members.contains(&t.id));
            }
            Some(color) if color >= 100 => {
                if let Some(group) = self.store.data.groups.iter_mut().find(|g| g.id == id) {
                    group.color = (color - 100) as u8;
                }
                self.store.save();
            }
            _ => {}
        }
        self.sync();
    }

    fn group_site(&mut self, host: &str) {
        let ids: Vec<TabId> = self.tabs.iter().filter(|t| address::host(&t.url) == host).map(|t| t.id).collect();
        if !host.is_empty() {
            let name = host.split('.').next().unwrap_or(host);
            let name = name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default() + &name[name.chars().next().map_or(0, char::len_utf8)..];
            self.new_group(&ids, name);
        }
    }

    /// Закрывает несколько вкладок разом. Текущую вызывающий сменил заранее.
    fn close_where(&mut self, out: impl Fn(&Tab) -> bool) {
        for tab in self.tabs.iter().filter(|t| out(t) && !t.url.is_empty()) {
            self.closed.push(tab.url.clone());
        }
        let gone: Vec<TabId> = self.tabs.iter().filter(|t| out(t)).map(|t| t.id).collect();
        let split = self.split.take_if(|s| gone.contains(&s.left) || gone.contains(&s.right)).is_some();
        self.tabs.retain(|t| !gone.contains(&t.id));
        for id in gone {
            self.drop_island(id);
        }
        self.regroup();
        if split {
            self.layout();
        }
        self.store.save();
        self.sync();
    }

    // ---------- тёмный вид сайтов ----------

    fn is_dark(&self, url: &str) -> bool {
        let settings = &self.store.data.settings;
        url.starts_with("http") && settings.dark_sites != settings.dark_except.contains(&address::host(url))
    }

    fn update_dark(&mut self, id: TabId) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return };
        let on = self.is_dark(&tab.url);
        let paint = on && !self.shades.get(&address::host(&tab.url)).copied().unwrap_or(false);
        let Some(tab) = self.tab_mut(id) else { return };
        if let Some(view) = &tab.view {
            // Выключенное состояние движку сообщаем, только если раньше включали.
            if on || tab.dark.0 {
                native::force_dark(view, on, paint);
            }
            if !tab.loading {
                let _ = view.evaluate_script(&dark_fix(paint));
            }
        }
        tab.dark = (on, paint);
    }

    /// Страница сообщила, тёмная ли она сама.
    fn shade(&mut self, id: TabId, own: bool) {
        let Some(host) = self.tabs.iter().find(|t| t.id == id).map(|t| address::host(&t.url)) else { return };
        if self.shades.len() > 500 {
            self.shades.clear();
        }
        let changed = self.shades.insert(host, own).unwrap_or(false) != own;
        if changed {
            self.update_dark(id);
        }
        // Страница только что появилась и о правках ещё не знает.
        if let Some((view, true)) = self.tab_mut(id).and_then(|t| Some((t.view.as_ref()?, t.dark.1))) {
            let _ = view.evaluate_script(&dark_fix(true));
        }
    }

    // ---------- перевод ----------

    fn run_translate(&self, id: TabId, auto: bool) {
        let to = network::language_code(&self.store.data.settings.language);
        let script = include_str!("translate.js").replace("__TO__", to).replace("__AUTO__", if auto { "true" } else { "false" });
        if let Some(view) = self.tabs.iter().find(|t| t.id == id).and_then(|t| t.view.as_ref()) {
            native::run_pressed(view, &script);
        }
    }

    /// Ответ страницы о переводе.
    fn translation(&mut self, id: TabId, state: &str, percent: u32) {
        let front = id == self.active;
        let Some(tab) = self.tab_mut(id) else { return };
        let Some((_, tries)) = &mut tab.translating else { return };
        let text = match state {
            "load" if percent > 0 => format!("Скачиваю словарь: {}%", percent.min(100)),
            "load" => "Скачиваю словарь, это один раз".into(),
            "done" => {
                // Дальше страницы этого сайта переводятся сами.
                *tries = 9;
                return;
            }
            "again" if *tries == 0 => {
                *tries = 1;
                return self.run_translate(id, false);
            }
            "same" | "off" | "fail" => {
                // На переведённом сайте встретилась страница на нужном языке: перевод остаётся включённым.
                if state == "same" && *tries == 9 {
                    return;
                }
                tab.translating = None;
                match state {
                    "same" => "Страница уже на этом языке".into(),
                    "fail" => "Не получилось перевести".to_string(),
                    _ => String::new(),
                }
            }
            "none" | "again" => {
                let asked = *tries != 9;
                tab.translating = None;
                let url = tab.url.clone();
                if let Some(url) = network::translate(&url, &self.store.data.settings.language).filter(|_| asked) {
                    if let Some(view) = self.tab_mut(id).and_then(|t| t.view.as_ref()) {
                        let _ = view.load_url(&url);
                    }
                    "Сам перевести не могу, открываю через Google".into()
                } else {
                    String::new()
                }
            }
            _ => return,
        };
        if front && !text.is_empty() {
            self.notice(&text);
        }
        self.sync();
    }

    /// Новая страница того же сайта переводится сама, на другом сайте перевод выключается.
    fn keep_translating(&mut self, id: TabId) {
        let Some(tab) = self.tab_mut(id) else { return };
        let Some((host, tries)) = &tab.translating else { return };
        if *host == address::host(&tab.url) && *tries == 9 {
            self.run_translate(id, true);
        } else {
            tab.translating = None;
        }
    }

    // ---------- масштаб ----------

    /// Ставит масштаб, с которым этот сайт смотрели в прошлый раз.
    fn restore_zoom(&mut self, id: TabId) {
        let Some(host) = self.tabs.iter().find(|t| t.id == id).map(|t| address::host(&t.url)) else { return };
        let factor = self.store.data.zooms.get(&host).copied().unwrap_or(1.0);
        let Some(tab) = self.tab_mut(id) else { return };
        if factor != 1.0 || tab.zoom != 1.0 {
            tab.zoom = factor;
            if let Some(view) = &tab.view {
                let _ = view.zoom(factor);
            }
        }
    }

    fn zoomed(&mut self, id: TabId, factor: f64) {
        let factor = (factor * 100.0).round() / 100.0;
        let Some(tab) = self.tab_mut(id).filter(|t| (t.zoom - factor).abs() > 0.004) else { return };
        tab.zoom = factor;
        let host = address::host(&tab.url);
        if factor == 1.0 {
            self.store.data.zooms.remove(&host);
        } else if !host.is_empty() {
            self.store.data.zooms.insert(host, factor);
        }
        self.store.save();
        if id == self.active {
            self.call_ui("showZoom", &factor);
        }
    }

    fn zoom_step(&mut self, step: i32) {
        let id = self.active;
        let Some(tab) = self.current().filter(|t| t.view.is_some()) else { return };
        let factor = zoom_next(tab.zoom, step);
        if let Some(view) = &tab.view {
            let _ = view.zoom(factor);
        }
        if factor == tab.zoom {
            self.call_ui("showZoom", &factor);
        }
        self.zoomed(id, factor);
    }

    // ---------- блокировщик ----------

    fn update_blocking(&self, id: TabId) {
        if let Some(tab) = self.tabs.iter().find(|t| t.id == id) {
            let settings = &self.store.data.settings;
            let host = address::host(&tab.url);
            tab.blocking.on.set(settings.block_ads && !settings.allowed_sites.contains(&host));
            tab.blocking.page.borrow_mut().clone_from(&tab.url);
        }
    }

    fn toggle_site(&mut self) {
        let Some(tab) = self.current() else { return };
        let (id, host) = (tab.id, address::host(&tab.url));
        if host.is_empty() {
            return;
        }
        if !self.store.data.settings.block_ads {
            self.notice("Блокировщик выключен в настройках");
            return;
        }
        let sites = &mut self.store.data.settings.allowed_sites;
        let allowed = !sites.contains(&host);
        if allowed {
            sites.push(host.clone());
        } else {
            sites.retain(|s| *s != host);
        }
        self.store.save();
        self.update_blocking(id);
        // Часть блокировщика живёт в самой странице, поэтому открываем её заново.
        self.unload(id);
        if let Some(index) = self.index(id) {
            self.create_view(index);
        }
        self.layout();
        let state = if allowed { "выключена" } else { "включена" };
        self.notice(&format!("Блокировка на {host} {state}"));
        self.sync();
    }

    // ---------- панель ИИ ----------

    fn open_ai(&mut self, question: Option<&str>) {
        let url = address::ask(question, &self.store.data.settings.ai);
        // Сервис не умеет принимать вопрос в адресе: открытый чат не перезагружаем.
        if question.is_some() && self.ai.is_some() && url == address::ask(None, &self.store.data.settings.ai) {
            return;
        }
        if let Some(view) = &self.ai {
            let _ = view.load_url(&url);
        } else {
            match self.open_page(AI, &url) {
                Ok(view) => self.ai = Some(view),
                Err(error) => self.notice(&format!("Панель ИИ не открылась: {error}")),
            }
        }
        self.layout();
        self.sync();
    }

    fn toggle_ai(&mut self) {
        if self.ai.take().is_some() {
            self.layout();
            self.focus_page();
            self.sync();
            return;
        }
        // Если открыт поиск, сразу задаём ИИ тот же вопрос.
        let question = self.current().and_then(|t| address::search_query(&t.url));
        self.open_ai(question.as_deref());
        if let Some(view) = &self.ai {
            let _ = view.focus();
        }
    }

    fn go(&mut self, text: &str) {
        let Some(url) = address::resolve(text, &self.store.data.settings.engine) else { return };
        let Some(index) = self.index(self.active) else { return };
        self.panel = None;
        self.monitor = None;
        self.tabs[index].url = url.clone();
        if let Some(view) = &self.tabs[index].view {
            let _ = view.load_url(&url);
            self.tabs[index].loading = true;
        } else {
            self.create_view(index);
        }
        self.layout();
        self.focus_page();
        self.sync();
        if self.store.data.settings.ai_on_search {
            if let Some(question) = address::search_query(&url) {
                self.open_ai(Some(&question));
            }
        }
    }

    // ---------- окно ----------

    /// Вместо страницы виден интерфейс: открыта панель или показывать нечего.
    fn expanded(&self) -> bool {
        let blank = |t: &Tab| t.view.is_none();
        self.panel.is_some() || !self.tabs.iter().any(|t| self.visible(t.id) && !blank(t))
    }

    fn frame(&self) -> Frame {
        let settings = &self.store.data.settings;
        let (top, left) = match settings.layout.as_str() {
            "two" => (84.0, 0.0),
            "side" => (46.0, 232.0),
            _ => (46.0, 0.0),
        };
        let free = self.maximized || settings.system_frame;
        let width = self.window.inner_size().to_logical::<f64>(self.window.scale_factor()).width;
        Frame {
            top,
            left,
            edge: if free { 0.0 } else { 5.0 },
            ai: if self.ai.is_some() { (width * 0.32).clamp(300.0, 460.0) } else { 0.0 },
            ai_top: 40.0,
            dock: if self.mixer { DOCK } else { 0.0 },
        }
    }

    fn page_bounds(&self) -> Rect {
        if self.fullscreen {
            return inset(&self.window, 0.0, 0.0, 0.0, 0.0);
        }
        let f = self.frame();
        inset(&self.window, f.top, f.left.max(f.edge), f.edge + f.ai, f.edge + f.dock)
    }

    /// Ширина островка и высота видео под его строкой.
    fn island_size(&self) -> (f64, f64) {
        let tab = self.tabs.iter().find(|t| Some(t.id) == self.island);
        let aspect = tab.map_or(16.0 / 9.0, |t| t.aspect);
        let window = self.window.inner_size().to_logical::<f64>(self.window.scale_factor());
        let width = if !tab.is_some_and(|t| t.video) {
            400.0
        } else if aspect < 1.0 { 300.0 } else { (window.width * 0.30).clamp(360.0, 560.0) };
        let width = width.min(window.width - 40.0);
        let video = if tab.is_some_and(|t| t.video) {
            (width / aspect).min(window.height - ISLAND_HEAD - 60.0)
        } else {
            ISLAND_CARD
        };
        (width.round(), video.round())
    }

    fn island_bounds(&self) -> Rect {
        let (width, video) = self.island_size();
        let window = self.window.inner_size().to_logical::<f64>(self.window.scale_factor());
        let left = ((window.width - width) / 2.0).round();
        inset(&self.window, ISLAND_HEAD, left, window.width - left - width, window.height - ISLAND_HEAD - video)
    }

    /// Вкладка, видео которой сейчас видно в островке.
    fn island_view(&self) -> Option<&Tab> {
        self.island_open.as_ref()?;
        self.tabs.iter().find(|t| Some(t.id) == self.island && !self.visible(t.id) && t.view.is_some())
    }

    fn unfold_island(&mut self) {
        if !self.store.data.settings.island || self.island.is_none_or(|id| self.visible(id)) || self.fullscreen {
            return;
        }
        if let Some(open) = &mut self.island_open {
            // Мышь вернулась, пока островок складывался.
            if !open.opening {
                let done = open.since.elapsed().min(ISLAND_SLIDE);
                open.since = Instant::now() - (ISLAND_SLIDE - done);
                open.opening = true;
            }
            return;
        }
        self.island_open =
            Some(OpenIsland { opening: true, since: Instant::now(), pinned: false, outside: None, used: false, next: Some(Instant::now()) });
        if let Some(tab) = self.island_view() {
            let (id, view) = (tab.id, tab.view.as_ref().unwrap());
            native::wake(view);
            let _ = view.set_background_color((0, 0, 0, 255));
            let _ = view.evaluate_script(&include_str!("mini.js").replace("__ON__", "true"));
            native::clip(view, Some((0, 1, 1, 1)));
            self.styled = Some(id);
        }
        self.layout();
        self.sync();
    }

    /// Убирает раскрытый островок сразу, без анимации.
    fn fold_island(&mut self) {
        if let Some(open) = self.island_open.take() {
            self.layout();
            if open.used {
                self.focus_page();
            }
            self.sync();
        }
    }

    /// Возвращает странице обычный вид перед тем, как показать её целиком.
    fn unstyle(&mut self, id: TabId) {
        if self.styled != Some(id) {
            return;
        }
        self.styled = None;
        if let Some(view) = self.tabs.iter().find(|t| t.id == id).and_then(|t| t.view.as_ref()) {
            native::clip(view, None);
            let _ = view.set_background_color((255, 255, 255, 255));
            let _ = view.evaluate_script(&include_str!("mini.js").replace("__ON__", "false"));
        }
    }

    /// Шаг анимации и проверка, не ушла ли мышь. Вызывается только при раскрытом островке.
    fn step_island(&mut self) {
        let (width, video) = self.island_size();
        let inside = self.pointer_inside(width, ISLAND_HEAD + video);
        let Some(open) = &mut self.island_open else { return };
        let now = Instant::now();
        let time = (now - open.since).as_secs_f64() / ISLAND_SLIDE.as_secs_f64();
        let moving = time < 1.0;
        let time = time.min(1.0);
        // Быстрый старт и мягкая остановка.
        let eased = 1.0 - (1.0 - time).powi(3);
        let shown = if open.opening { eased } else { 1.0 - eased };

        if !open.opening && !moving {
            self.fold_island();
            return;
        }
        let mut folding = false;
        if open.opening {
            if inside || open.pinned {
                open.outside = None;
            } else if open.outside.get_or_insert(now).elapsed() > Duration::from_millis(280) {
                (open.opening, open.since, folding) = (false, now, true);
            }
        }
        open.next = if moving || folding {
            Some(now + Duration::from_millis(12))
        } else if open.pinned {
            None
        } else {
            Some(now + Duration::from_millis(120))
        };
        if moving || folding {
            let shown = if folding { 1.0 } else { shown };
            if let Some(view) = self.island_view().and_then(|t| t.view.as_ref()) {
                let scale = self.window.scale_factor();
                let px = |v: f64| (v * scale).round() as i32;
                // Растём вместе с чёлкой: от её ширины до полной.
                let part = ISLAND_WIDTH + (width - ISLAND_WIDTH) * shown;
                let shape = (px((width - part) / 2.0), px(part), px(video * shown).max(1), px(18.0));
                native::clip(view, Some(shape));
            }
        }
        if folding {
            self.sync();
        }
    }

    fn pointer_inside(&self, width: f64, height: f64) -> bool {
        let (Ok(pointer), Ok(corner)) = (self.window.cursor_position(), self.window.inner_position()) else {
            return false;
        };
        let scale = self.window.scale_factor();
        let x = (pointer.x - corner.x as f64) / scale;
        let y = (pointer.y - corner.y as f64) / scale;
        let middle = self.window.inner_size().to_logical::<f64>(scale).width / 2.0;
        (x - middle).abs() <= width / 2.0 + 10.0 && (-10.0..=height + 14.0).contains(&y)
    }

    fn drop_island(&mut self, id: TabId) {
        if self.styled == Some(id) {
            self.styled = None;
            if let Some(view) = self.tabs.iter().find(|t| t.id == id).and_then(|t| t.view.as_ref()) {
                native::clip(view, None);
            }
        }
        if self.island == Some(id) {
            self.fold_island();
            // Если в другой вкладке что-то ещё играет, островок переходит к ней.
            self.island = self.tabs.iter().find(|t| t.playing && t.id != id && !self.visible(t.id)).map(|t| t.id);
            self.sync();
        }
    }

    /// Сайт начал играть что-то другое: подгоняем раскрытый островок под новое содержимое.
    fn refit_island(&mut self) {
        if let Some(view) = self.island_view().and_then(|t| t.view.as_ref()) {
            let _ = view.evaluate_script(&include_str!("mini.js").replace("__ON__", "true"));
        }
        if let Some(open) = &mut self.island_open {
            // Обрезку пересчитает следующий шаг.
            open.since = Instant::now() - ISLAND_SLIDE + Duration::from_millis(20);
            open.next = Some(Instant::now());
            self.layout();
        }
    }

    fn ai_bounds(&self) -> Rect {
        let f = self.frame();
        let width = self.window.inner_size().to_logical::<f64>(self.window.scale_factor()).width;
        inset(&self.window, f.top + f.ai_top, width - f.edge - f.ai + 1.0, f.edge, f.edge + f.dock)
    }

    fn layout(&mut self) {
        let expanded = self.expanded();
        let away = self.out_of_sight();
        if away != self.hidden_since.is_some() {
            self.hidden_since = away.then(Instant::now);
        }
        let corner = self.island_bounds();
        // На весь экран открыта только текущая страница, соседняя прячется.
        let open: HashMap<TabId, Rect> = self
            .tabs
            .iter()
            .filter(|t| if self.fullscreen { t.id == self.active } else { self.visible(t.id) })
            .map(|t| (t.id, self.pane_bounds(t.id)))
            .collect();
        let mini = self.island_view().filter(|_| !self.fullscreen).map(|t| t.id);
        let island = self.island;
        let low = self.store.data.settings.mode != "max" || self.game();
        for tab in &mut self.tabs {
            let Some(view) = &tab.view else { continue };
            let current = open.contains_key(&tab.id) && !expanded;
            // Видео и звонок в текущей вкладке не прерываем, даже если окно закрыто игрой.
            let small = mini == Some(tab.id) && !open.contains_key(&tab.id);
            let show = (small && !away)
                || (current && (!away || (!self.minimized && (tab.call || native::is_playing(view)))));
            if show {
                let _ = view.set_bounds(if small { corner } else { open[&tab.id] });
            }
            if show != tab.shown {
                let _ = view.set_visible(show);
                tab.shown = show;
                if show {
                    if tab.mix_stale {
                        self.mix_at.get_or_insert(Instant::now() + Duration::from_millis(200));
                    }
                    tab.frozen = false;
                }
                // Островок открывают часто, сбрасывать кэш видео каждый раз незачем.
                if (low || show) && Some(tab.id) != island {
                    native::set_low_memory(view, !show);
                }
            }
        }
        // Видео в островке всегда поверх страницы.
        let video = mini.and_then(|id| self.tabs.iter().find(|t| t.id == id));
        if let Some(view) = video.and_then(|t| t.view.as_ref()) {
            native::raise(view);
        }
        if let Some(view) = &self.ai {
            let _ = view.set_bounds(self.ai_bounds());
            let _ = view.set_visible(!self.fullscreen && !away);
        }
        if !away {
            let _ = self.ui.set_bounds(inset(&self.window, 0.0, 0.0, 0.0, 0.0));
        }
        let _ = self.ui.set_visible(!away);
        // Набор скрытых вкладок изменился, пересчитываем правила.
        self.policy_at = Some(Instant::now());
    }

    fn resized(&mut self) {
        self.minimized = self.window.is_minimized();
        let maximized = self.window.is_maximized();
        let changed = maximized != self.maximized;
        self.maximized = maximized;
        self.layout();
        if changed || self.ai.is_some() || self.split.is_some() {
            self.sync();
        }
        if let (false, Some(monitor)) = (self.minimized, &mut self.monitor) {
            monitor.next.get_or_insert(Instant::now());
        }
    }

    fn leave_fullscreen(&mut self) {
        if self.fullscreen {
            self.fullscreen = false;
            self.window.set_fullscreen(None);
        }
    }

    fn focus_page(&self) {
        if self.panel.is_some() {
            let _ = self.ui.focus();
        } else if self.current().is_none_or(|t| t.view.is_none()) {
            self.focus_address();
        } else if let Some(view) = self.current().and_then(|t| t.view.as_ref()) {
            let _ = view.focus();
        }
    }

    fn focus_address(&self) {
        let _ = self.ui.focus();
        // Сработает после обновления интерфейса, иначе курсор попадёт не в ту строку.
        self.want_address.set(true);
    }

    // ---------- связь с интерфейсом ----------

    fn call_ui(&self, function: &str, value: &impl Serialize) {
        if let Ok(json) = serde_json::to_string(value) {
            let _ = self.ui.evaluate_script(&format!("window.{function} && {function}({json})"));
        }
    }

    fn notice(&self, text: &str) {
        self.call_ui("notice", &text);
    }

    /// Помечает интерфейс устаревшим. Обновится он один раз в `refresh_ui`.
    fn sync(&self) {
        self.stale.set(true);
    }

    fn refresh_ui(&mut self) {
        // Свёрнутому окну обновления не нужны, накопятся до возвращения.
        if self.ready_ms == 0 || self.out_of_sight() {
            return;
        }
        let tabs = std::mem::take(&mut self.stale_tabs);
        if self.stale.replace(false) {
            self.render();
        } else {
            for tab in self.tabs.iter().filter(|t| tabs.contains(&t.id)) {
                self.call_ui("setTab", &TabState::of(tab));
            }
        }
        if !tabs.is_empty() {
            self.update_title();
        }
        if self.panel.as_deref() == Some("logins") && std::mem::take(&mut self.stale_logins) {
            let here = self.current().map(|t| self.vault.matching(&t.url)).unwrap_or_default();
            self.call_ui("setLogins", &(&self.vault.entries, here));
        }
        if self.panel.as_deref() == Some("downloads") && std::mem::take(&mut self.stale_downloads) {
            self.call_ui("setDownloads", &self.downloads);
        }
        if let Some(id) = self.want_name.take() {
            let _ = self.ui.focus();
            self.call_ui("nameGroup", &id);
        }
        if self.want_address.replace(false) {
            let _ = self.ui.evaluate_script("focusAddress()");
        }
    }

    fn update_title(&self) {
        let Some(tab) = self.current() else { return };
        let name = match self.profiles.iter().find(|p| p.id == self.place.id && p.id != 0) {
            _ if self.place.private => format!("{APP_NAME} (приватно)"),
            Some(profile) => format!("{APP_NAME} ({})", profile.name),
            None => APP_NAME.into(),
        };
        if tab.title.is_empty() {
            self.window.set_title(&name);
        } else {
            self.window.set_title(&format!("{} — {name}", tab.title));
        }
    }

    fn render(&self) {
        let Some(tab) = self.current() else { return };
        let can = |f: fn(&WebView) -> wry::Result<bool>| {
            tab.view.as_ref().is_some_and(|v| f(v).unwrap_or(false))
        };
        self.call_ui(
            "render",
            &UiState {
                tabs: self.tabs.iter().map(TabState::of).collect(),
                groups: &self.store.data.groups,
                dark: self.is_dark(&tab.url),
                zoom: tab.zoom,
                active: self.active,
                back: can(WebView::can_go_back),
                forward: can(WebView::can_go_forward),
                bookmarked: self.store.is_bookmarked(&tab.url),
                panel: self.panel.as_deref(),
                settings: &self.store.data.settings,
                engines: address::ENGINES.iter().map(|e| (e.0, e.1)).collect(),
                assistants: address::ASSISTANTS.iter().map(|a| (a.0, a.1)).collect(),
                frame: self.frame(),
                maximized: self.maximized,
                blocked: tab.blocked,
                blocking: tab.blocking.on.get(),
                page: tab.view.is_some() && self.pair().is_none_or(|s| self.tabs.iter().all(|t| (t.id != s.left && t.id != s.right) || t.view.is_some())),
                game: self.game(),
                island: self
                    .tabs
                    .iter()
                    .find(|t| self.store.data.settings.island && Some(t.id) == self.island && !self.visible(t.id))
                    .map(|t| Island {
                        title: match (t.track.title.as_str(), t.track.artist.as_str()) {
                            ("", _) => t.title.clone(),
                            (name, "") => name.to_string(),
                            (name, artist) => format!("{name} · {artist}"),
                        },
                        art: if t.video { "" } else { &t.track.art },
                        live: t.live,
                        video: t.video,
                        url: &t.url,
                        playing: t.playing,
                        open: self.island_open.as_ref().is_some_and(|o| o.opening),
                        pinned: self.island_open.as_ref().is_some_and(|o| o.pinned),
                        width: self.island_size().0,
                    }),
                downloads: (self.downloads.iter().filter(|d| d.state == "loading").count(), self.downloads.len()),
                agents: network::AGENTS,
                rules: blocker::count(),
                translated: tab.translating.is_some() || network::is_translated(&tab.url),
                logins: (self.vault.matching(&tab.url).len(), self.vault.entries.len()),
                restart: !self.place.private
                    && (BROWSER_ARGS.get() != Some(&browser_args(&self.store.data.settings))
                    || EXTENSIONS.get() != Some(&self.store.data.settings.extensions)),
                net: &self.net,
                fresh: &self.fresh,
                version: update::VERSION,
                installed: self.installed,
                mixed: tab.mix.as_ref().is_some_and(|m| m.on),
                discord_note: self.discord_note(),
                discord: !discord::app().is_empty() && !self.place.private,
                tunnel: tunnel(),
                profile: self.profiles.iter().find(|p| p.id == self.place.id),
                profiles: &self.profiles,
                private: self.place.private,
                split: self.pair().map(|s| SplitState { left: s.left, right: s.right, panes: self.panes(s.ratio) }),
                mixer: self.mix_target().and_then(|id| self.tabs.iter().find(|t| t.id == id)).map(|t| MixerState {
                    id: t.id,
                    title: if t.track.title.is_empty() { t.title.clone() } else { t.track.title.clone() },
                    url: &t.url,
                    art: &t.track.art,
                    mix: t.mix.clone().unwrap_or_else(|| self.mix_for(&address::host(&t.url))),
                    everywhere: !self.store.data.own_mixes.contains_key(&address::host(&t.url)),
                }),
            },
        );
        self.update_title();
    }

    /// Вся история нужна только открытой панели, для подсказок хватает последних записей.
    fn sync_history(&self) {
        let all = &self.store.data.history;
        let from = if self.panel.as_deref() == Some("history") { 0 } else { all.len().saturating_sub(300) };
        self.call_ui("setHistory", &&all[from..]);
    }

    fn sync_bookmarks(&self) {
        self.call_ui("setBookmarks", &self.store.data.bookmarks);
        self.sync();
    }

    fn set_panel(&mut self, name: Option<String>) {
        self.panel = if self.panel == name { None } else { name };
        self.monitor = (self.panel.as_deref() == Some("tasks")).then(|| Monitor {
            gpu: metrics::Gpu::new(),
            previous: HashMap::new(),
            at: Instant::now(),
            next: Some(Instant::now()),
        });
        if self.panel.as_deref() == Some("history") {
            self.sync_history();
        }
        if self.panel.as_deref() == Some("files") {
            self.run(self.active, include_str!("files.js"));
        }
        if self.panel.as_deref() == Some("profiles") {
            // Их могли изменить из другого окна.
            self.profiles = profiles::list(&self.place.root);
        }
        self.stale_downloads = self.panel.as_deref() == Some("downloads");
        self.stale_logins = self.panel.as_deref() == Some("logins");
        self.layout();
        self.sync();
        self.focus_page();
    }

    fn save_session(&mut self) {
        let open: Vec<&Tab> = self.tabs.iter().filter(|t| !t.url.is_empty()).collect();
        self.store.data.active = open.iter().position(|t| t.id == self.active).unwrap_or(open.len());
        self.store.data.session = open
            .iter()
            .map(|t| Page { url: t.url.clone(), title: t.title.clone(), at: 0, group: t.group, pinned: t.pinned })
            .collect();
        self.store.save();
    }

    // ---------- события ----------

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Ui(command) => self.ui_command(command),
            Msg::Key(id, what) => {
                // Команды принимаем только от вкладки, которую видит пользователь.
                if let Some(json) = what.strip_prefix("track") {
                    if let (Some(tab), Ok(track)) = (self.tab_mut(id), serde_json::from_str::<Track>(json)) {
                        tab.track = track;
                        self.sync();
                    }
                } else if let Some(json) = what.strip_prefix("time=") {
                    if let (Some(tab), Ok((at, length))) = (self.tab_mut(id), serde_json::from_str::<(f64, f64)>(json)) {
                        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
                        let start = now - at.clamp(0.0, 1e6);
                        // У радио и бесконечных потоков длины нет.
                        let known = (5.0..4.0 * 3600.0).contains(&length);
                        tab.clock = (start as u64, if known { (start + length) as u64 } else { 0 });
                    }
                } else if let Some(json) = what.strip_prefix("css") {
                    self.hide_ads(id, json);
                } else if let Some(json) = what.strip_prefix("mix=") {
                    if let (true, Ok(info)) = (self.mix_watch == Some(id), serde_json::from_str::<MixInfo>(json)) {
                        self.call_ui("setMix", &info);
                    }
                } else if let Some(json) = what.strip_prefix("files=") {
                    if let (true, Ok(files)) = (id == self.active && self.panel.as_deref() == Some("files"), serde_json::from_str::<PageFiles>(json)) {
                        self.call_ui("setFiles", &files);
                    }
                } else if let Some(json) = what.strip_prefix("tr=") {
                    #[derive(serde::Deserialize)]
                    struct Said {
                        state: String,
                        percent: u32,
                    }
                    if let Ok(said) = serde_json::from_str::<Said>(json) {
                        self.translation(id, &said.state, said.percent);
                    }
                } else if let Some(text) = what.strip_prefix("pick=") {
                    if id == AI {
                        self.notice(if text == "ok" { "Текст в чате. Проверь и отправь" } else { "Не нашёл, куда вставить текст. Возможно, нужно войти в чат" });
                    } else if self.pick.as_ref().is_some_and(|p| p.0 == id && p.2 > Instant::now()) {
                        let kind = self.pick.take().unwrap().1;
                        self.ask_about(&kind, text);
                    }
                } else if let Some(typed) = what.strip_prefix("login=") {
                    // Адрес берём свой, а не со слов страницы.
                    if id == self.active && self.panel.is_none() && self.store.data.settings.fill_passwords {
                        let best = self.current().and_then(|t| self.vault.best(&t.url, typed));
                        if let Some(login) = best {
                            self.fill(login, true);
                        }
                    }
                } else if let Some(own) = what.strip_prefix("shade") {
                    self.shade(id, own == "1");
                } else if what == "focus" {
                    self.focus_pane(id);
                } else if what == "used" {
                    if let Some(open) = &mut self.island_open {
                        open.used = true;
                    }
                } else if ["play", "pause", "video", "live"].iter().any(|k| what.starts_with(k)) {
                    self.media(id, &what);
                } else if matches!(what.as_str(), "dirty" | "clean" | "call") {
                    if let Some(tab) = self.tab_mut(id) {
                        match what.as_str() {
                            "call" => tab.call = true,
                            state => tab.dirty = state == "dirty",
                        }
                    }
                } else if id == AI || (Some(id) == self.island && !self.visible(id) && self.island_open.is_some()) {
                    // На весь экран и «назад» относятся к странице, а не к панели.
                    if !matches!(what.as_str(), "fullscreen" | "windowed" | "back" | "forward") {
                        self.key(&what);
                    }
                } else if id == self.active {
                    self.key(&what);
                }
            }
            Msg::Load(id, event, url) => {
                let started = matches!(event, PageLoadEvent::Started);
                if id == AI && !started && self.paste.is_some() {
                    self.paste_question();
                }
                let Some(tab) = self.tab_mut(id) else { return };
                tab.loading = started;
                if !url.is_empty() && url != "about:blank" {
                    if tab.url != url && started {
                        tab.title.clear();
                    }
                    tab.url = url;
                }
                if started {
                    tab.blocked = 0;
                    (tab.dirty, tab.call, tab.playing, tab.live) = (false, false, false, false);
                    tab.track = Track::default();
                    if started {
                        self.drop_island(id);
                    }
                    self.update_blocking(id);
                    self.restore_zoom(id);
                }
                self.update_dark(id);
                if started && id == self.active && self.fullscreen {
                    self.leave_fullscreen();
                    self.layout();
                }
                if !started {
                    self.record(id);
                    // На новой странице эквалайзер нужно поставить заново.
                    self.restore_mix(id);
                    self.keep_translating(id);
                }
                self.sync();
            }
            Msg::Title(id, title) => {
                let Some(tab) = self.tab_mut(id) else { return };
                tab.title = title;
                // Сайты вроде YouTube меняют адрес без загрузки страницы, но заголовок меняют всегда.
                let address = tab.view.as_ref().and_then(|v| v.url().ok());
                match address {
                    Some(url) if url.starts_with("http") && url != tab.url => {
                        tab.url = url;
                        self.record(id);
                    }
                    _ => {
                        self.stale_tabs.push(id);
                        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return };
                        self.store.retitle(&tab.url, &tab.title);
                        return;
                    }
                }
                self.sync();
            }
            Msg::Frozen(id, ok) => {
                if let Some(tab) = self.tab_mut(id) {
                    tab.frozen = ok && !tab.shown;
                }
            }
            Msg::DownloadStarted(id, url, path) => {
                if let Some(tab) = self.tab_mut(id) {
                    tab.downloads += 1;
                }
                let next = self.downloads.first().map_or(1, |d| d.id + 1);
                let site = self.tabs.iter().find(|t| t.id == id).map(|t| address::host(&t.url)).unwrap_or_default();
                let name = file_name(Some(path.clone()), &url);
                let new = Download { id: next, name, site, received: 0, total: 0, state: "loading", url, path };
                self.downloads.insert(0, new);
                self.downloads.truncate(200);
                self.stale_downloads = true;
                self.sync();
            }
            Msg::DownloadProgress(path, received, total) => {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.path == path && d.state == "loading") {
                    (d.received, d.total) = (received, total);
                    self.stale_downloads = true;
                }
            }
            Msg::DownloadDone(id, url, path, ok) => {
                if let Some(tab) = self.tab_mut(id) {
                    tab.downloads = tab.downloads.saturating_sub(1);
                }
                let same = |d: &&mut Download| {
                    d.state == "loading" && path.as_ref().map_or(d.url == url, |p| d.path == *p)
                };
                if let Some(d) = self.downloads.iter_mut().find(same) {
                    d.state = if ok { "done" } else { "failed" };
                    native::forget_download(&d.path);
                } else if let Some(path) = path.filter(|p| self.downloads.iter().all(|d| d.path != *p)) {
                    // О начале движок не сообщил, но файл в списке всё равно нужен.
                    let next = self.downloads.first().map_or(1, |d| d.id + 1);
                    let name = file_name(Some(path.clone()), &url);
                    let state = if ok { "done" } else { "failed" };
                    let new = Download { id: next, name, site: address::host(&url), received: 0, total: 0, state, url, path };
                    self.downloads.insert(0, new);
                }
                self.stale_downloads = true;
                self.policy_at = Some(Instant::now());
                self.sync();
            }
            Msg::Crashed(id, crash) => self.crashed(id, crash),
            Msg::Vpn(outcome) => {
                let text = match outcome {
                    vpn::Outcome::Ready => {
                        self.store.data.settings.vpn = true;
                        self.store.save();
                        "WARP подключён. Осталось перезапустить Qenix"
                    }
                    vpn::Outcome::WholeSystem => {
                        self.check_net();
                        "WARP уже включён для всего компьютера, Qenix тоже идёт через него"
                    }
                    vpn::Outcome::Missing => {
                        self.open_tab("https://one.one.one.one/".into());
                        "Установи WARP, открой его один раз, прими условия и включи VPN снова"
                    }
                    vpn::Outcome::Failed => "WARP не ответил. Открой его, прими условия и попробуй ещё раз",
                };
                self.sync();
                self.notice(text);
            }
            Msg::WarpUp(outcome) => {
                self.check_net();
                if outcome == vpn::Outcome::WholeSystem {
                    self.notice("WARP уже включён для всего компьютера. Выключи VPN в Qenix и перезапусти его");
                }
            }
            Msg::Update(answer, asked) => {
                let state = match &answer {
                    Ok(Some(_)) => "found",
                    Ok(None) => "latest",
                    // Сам Qenix о неудаче молчит и попробует позже.
                    Err(()) if asked => "failed",
                    Err(()) => "",
                };
                self.fresh = Fresh { state, found: answer.ok().flatten() };
                self.sync();
            }
            Msg::Installed(result) => {
                match result {
                    Ok(version) => {
                        self.fresh.state = "ready";
                        self.notice(&format!("Qenix {version} установлен. Осталось перезапустить"));
                    }
                    Err(text) => {
                        self.fresh.state = if self.fresh.found.is_some() { "found" } else { "" };
                        self.notice(&text);
                    }
                }
                self.sync();
            }
            Msg::Discord(state) => {
                self.discord_state = Some(state);
                self.sync();
            }
            Msg::Trace(text) => self.net_answer(&text),
            Msg::Picked(id, what) => match what {
                Picked::Ask(kind, text) => self.ask_about(kind, &text),
                Picked::Save(url) => self.grab(id, &url),
                Picked::Private(url) => drop(self.place.launch(self.place.id, true, &[&url])),
            },
            Msg::Zoom(id, factor) => self.zoomed(id, factor),
            Msg::Audio(id, on) => {
                let Some(tab) = self.tab_mut(id) else { return };
                if on && !tab.playing {
                    tab.heard_at = Some(Instant::now());
                    self.audio_at.get_or_insert(Instant::now() + Duration::from_secs(4));
                } else if !on {
                    tab.heard_at = None;
                    if tab.heard {
                        (tab.playing, tab.heard) = (false, false);
                        self.sync();
                    }
                }
            }
            Msg::Processes(list) => self.show_processes(list),
            Msg::Foreground => {
                // Игра может занять экран не сразу, поэтому проверяем чуть позже.
                self.cover_at = Some(Instant::now() + Duration::from_millis(1500));
            }
            Msg::Outside(addresses) => {
                self.window.set_minimized(false);
                self.window.set_focus();
                if addresses.is_empty() {
                    self.new_tab();
                }
                for text in addresses.into_iter().filter(|a| a != profiles::SHOW) {
                    if let Some(url) = address::resolve(&text, &self.store.data.settings.engine) {
                        self.open_tab(url);
                    }
                }
            }
            Msg::Blocked(id) => {
                let Some(tab) = self.tab_mut(id) else { return };
                tab.blocked += 1;
                let count = tab.blocked;
                if id == self.active {
                    self.call_ui("setBlocked", &count);
                }
            }
            Msg::OpenTab(url) => self.open_tab(url),
            Msg::Notice(text) => self.notice(&text),
        }
    }

    /// Страница сообщила, что у неё играет: play, pause, video1.778 или live1.778.
    fn media(&mut self, id: TabId, what: &str) {
        let Some(tab) = self.tab_mut(id) else { return };
        let was_live = tab.live;
        tab.playing = what != "pause";
        tab.heard = false;
        if tab.playing {
            let shape = what.strip_prefix("video").or(what.strip_prefix("live"));
            tab.live = what.starts_with("live");
            tab.video = shape.is_some();
            let aspect = shape.and_then(|s| s.parse().ok()).unwrap_or(16.0 / 9.0);
            tab.aspect = f64::clamp(aspect, 0.4, 2.6);
            if !self.visible(id) || self.pair().is_none() {
                self.island = Some(id);
            }
            self.refit_island();
        } else {
            tab.live = false;
            self.policy_at = Some(Instant::now() + Duration::from_secs(1));
            // Трансляция закончилась, показывать больше нечего.
            if was_live {
                self.drop_island(id);
            }
        }
        self.sync();
    }

    /// Звук без плеера в разметке. Короткие сигналы (сообщение, уведомление) не считаются.
    fn check_audio(&mut self) {
        self.audio_at = None;
        let now = Instant::now();
        let mut found = None;
        for tab in &mut self.tabs {
            let Some(since) = tab.heard_at else { continue };
            if now - since < Duration::from_secs(4) {
                self.audio_at = Some(since + Duration::from_secs(4));
                continue;
            }
            tab.heard_at = None;
            if !tab.playing && tab.view.as_ref().is_some_and(native::is_playing) {
                (tab.playing, tab.heard, tab.video, tab.live) = (true, true, false, false);
                found = Some(tab.id);
            }
        }
        if found.is_some() {
            self.island = found;
            self.sync();
        }
    }

    /// Отвечает странице, какие из её блоков рекламные.
    fn hide_ads(&mut self, id: TabId, json: &str) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return };
        let Ok((classes, ids)) = serde_json::from_str::<(Vec<String>, Vec<String>)>(json) else { return };
        if !tab.blocking.on.get() {
            return;
        }
        let answer = blocker::hide(&tab.url, &classes, &ids);
        if let (Some(view), Ok(list)) = (&tab.view, serde_json::to_string(&answer.selectors)) {
            if answer.done || !answer.selectors.is_empty() {
                let _ = view.evaluate_script(&format!("document[Symbol.for('iskra.hide')]?.({list}, {})", answer.done));
            }
        }
    }

    /// Подставляет логин в открытую страницу: по нажатию или сама, если на ней форма входа.
    fn fill(&mut self, id: usize, auto: bool) {
        let Some(tab) = self.current() else { return };
        let Some((user, password)) = self.vault.secret(id, &tab.url) else {
            if !auto {
                self.notice("Этот пароль от другого сайта");
            }
            return;
        };
        let host = url::Url::parse(&tab.url).ok().and_then(|u| u.host_str().map(String::from));
        if let (Some(view), Ok(data)) = (&tab.view, serde_json::to_string(&(host, user, password, auto))) {
            let _ = view.evaluate_script(&FILL_LOGIN.replace("__DATA__", &data));
        }
    }

    fn crashed(&mut self, id: TabId, crash: Crash) {
        match crash {
            Crash::Hung if id == self.active => {
                self.notice("Сайт не отвечает. Вкладку можно закрыть через Ctrl+W")
            }
            Crash::Hung => {}
            // Движок упал целиком: быстрее и надёжнее перезапустить браузер, вкладки вернутся.
            Crash::Browser => {
                self.save_session();
                self.store.close();
                if self.started.elapsed() > Duration::from_secs(30) {
                    self.relaunch();
                }
                self.place.leave();
                std::process::exit(1);
            }
            Crash::Page if id == UI => drop(self.ui.reload()),
            Crash::Page => {
                self.unload(id);
                let Some(index) = self.index(id) else { return };
                let again = self.tabs[index].crashed.is_some_and(|t| t.elapsed() < Duration::from_secs(20));
                self.tabs[index].crashed = Some(Instant::now());
                if id == self.active && !again {
                    self.create_view(index);
                    self.notice("Страница упала и загружена заново");
                }
                self.layout();
                self.sync();
            }
        }
    }

    fn record(&mut self, id: TabId) {
        // Приватное окно истории не ведёт даже в памяти.
        if self.place.private {
            return;
        }
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return };
        if tab.url.starts_with("http") {
            self.store.visit(&tab.url, &tab.title);
            self.store.save();
            if let Some(page) = self.store.data.history.last() {
                self.call_ui("addVisit", page);
            }
        }
    }

    fn ui_command(&mut self, command: UiCommand) {
        match command {
            UiCommand::Ready => {
                if self.ready_ms == 0 {
                    #[cfg(windows)]
                    let elapsed = metrics::since_start();
                    #[cfg(not(windows))]
                    let elapsed = self.started.elapsed().as_millis() as u64;
                    self.ready_ms = elapsed.max(1);
                    // Новая версия запустилась, старая больше не нужна.
                    update::tidy();
                    if update::installed() {
                        std::thread::spawn(native::rename_old);
                    }
                    if std::env::var_os("ISKRA_TRACE").is_some() {
                        eprintln!("интерфейс готов через {} мс", self.ready_ms);
                    }
                }
                self.sync_history();
                self.sync_bookmarks();
                if self.expanded() {
                    self.focus_address();
                }
            }
            UiCommand::Go { text } => self.go(&text),
            UiCommand::Open { url } => self.open_tab(url),
            UiCommand::NewTab => self.new_tab(),
            UiCommand::CloseTab { id } => self.close_by_hand(id),
            UiCommand::SelectTab { id } => self.select(id),
            UiCommand::CloseEmpty => {
                // Текущую не трогаем, чтобы открытая панель не закрылась под рукой.
                let active = self.active;
                self.tabs.retain(|t| t.id == active || !t.url.is_empty());
                if self.split.is_some_and(|s| self.index(s.left).is_none() || self.index(s.right).is_none()) {
                    self.split = None;
                    self.layout();
                }
                self.sync();
            }
            UiCommand::MoveTab { id, to } => {
                if let Some(from) = self.index(id) {
                    let tab = self.tabs.remove(from);
                    let to = to.min(self.tabs.len());
                    self.tabs.insert(to, tab);
                    // Вкладку внесли внутрь группы или вынесли из неё.
                    let side = |i: Option<usize>| i.and_then(|i| self.tabs.get(i)).and_then(|t| t.group);
                    let (left, right, own) = (side(to.checked_sub(1)), side(Some(to + 1)), self.tabs[to].group);
                    if left.is_some() && left == right {
                        self.tabs[to].group = left;
                    } else if own.is_some() && own != left && own != right {
                        self.tabs[to].group = None;
                    }
                    self.regroup();
                    self.sync();
                }
            }
            UiCommand::Key { what } => self.key(&what),
            UiCommand::Reload => {
                if let Some(view) = self.current().and_then(|t| t.view.as_ref()) {
                    let _ = view.reload();
                }
            }
            UiCommand::Panel { name } => self.set_panel(name),
            UiCommand::RemoveBookmark { url } => {
                self.store.data.bookmarks.retain(|p| p.url != url);
                self.store.save();
                self.sync_bookmarks();
            }
            UiCommand::RemoveHistory { url, at } => {
                self.store.data.history.retain(|p| p.url != url || p.at != at);
                self.store.save();
                self.sync_history();
            }
            UiCommand::ClearHistory => {
                self.store.data.history.clear();
                self.store.data.zooms.clear();
                self.store.save();
                self.sync_history();
            }
            UiCommand::Settings { mut settings } => {
                if settings.proxy_on && network::proxy(&settings.proxy).is_none() {
                    settings.proxy_on = false;
                    self.notice("Сначала впиши адрес прокси");
                }
                let old = std::mem::replace(&mut self.store.data.settings, settings);
                self.store.save();
                let new = &self.store.data.settings;
                let light = |m: &str| matches!(m, "memory" | "game");
                if light(&old.mode) != light(&new.mode) {
                    self.notice("Режим включён. Размер кэша изменится после перезапуска");
                }
                let new = &self.store.data.settings;
                if old.system_frame != new.system_frame {
                    self.window.set_decorations(new.system_frame);
                }
                if old.agent != new.agent {
                    // User-Agent задаётся при создании страницы, поэтому открываем её заново.
                    let ids: Vec<TabId> =
                        self.tabs.iter().filter(|t| t.downloads == 0 && !t.dirty).map(|t| t.id).collect();
                    ids.into_iter().for_each(|id| self.unload(id));
                    self.wake_visible();
                }
                let new = &self.store.data.settings;
                let dark = old.dark_sites != new.dark_sites;
                let no_island = old.island && !new.island;
                if old.save_passwords != new.save_passwords {
                    for view in self.tabs.iter().filter_map(|t| t.view.as_ref()) {
                        native::offer_passwords(view, new.save_passwords && !self.place.private);
                    }
                }
                if old.ai != new.ai && self.ai.is_some() {
                    self.open_ai(None);
                }
                for tab in &self.tabs {
                    self.update_blocking(tab.id);
                }
                if no_island {
                    self.fold_island();
                }
                if dark {
                    // Исключения относились к прежнему выбору.
                    self.store.data.settings.dark_except.clear();
                    let ids: Vec<TabId> = self.tabs.iter().map(|t| t.id).collect();
                    ids.into_iter().for_each(|id| self.update_dark(id));
                }
                self.layout();
                self.sync();
            }
            UiCommand::Import => {
                let found = import::bookmarks(&import_root());
                let text = if found.is_empty() {
                    "Закладки других браузеров не найдены".to_string()
                } else {
                    format!("Новых закладок: {}", self.store.add_bookmarks(found))
                };
                self.store.save();
                self.sync_bookmarks();
                self.notice(&text);
            }
            UiCommand::ToggleSite => self.toggle_site(),
            UiCommand::IslandPlay => {
                if let Some(view) = self.island.and_then(|id| self.tab_mut(id)).and_then(|t| {
                    t.frozen = false;
                    t.view.as_ref()
                }) {
                    native::wake(view);
                    let _ = view.evaluate_script(TOGGLE_MEDIA);
                }
            }
            UiCommand::IslandHover => self.unfold_island(),
            UiCommand::TabMenu { id } => self.tab_menu(id),
            UiCommand::GroupMenu { id } => self.group_menu(id),
            UiCommand::GroupToggle { id } => self.toggle_group(id),
            UiCommand::GroupName { id, name } => {
                if let Some(group) = self.store.data.groups.iter_mut().find(|g| g.id == id) {
                    group.name = name.trim().chars().take(40).collect();
                }
                self.store.save();
                self.sync();
            }
            UiCommand::CloseOthers => {
                let active = self.active;
                let gone: Vec<TabId> = self.tabs.iter().filter(|t| t.id != active && !self.is_kept(t)).map(|t| t.id).collect();
                self.close_where(|t| gone.contains(&t.id));
            }
            UiCommand::GroupSite => {
                let host = self.current().map(|t| address::host(&t.url)).unwrap_or_default();
                self.group_site(&host);
            }
            UiCommand::Reader => self.key("reader"),
            UiCommand::Zoom { step } => self.zoom_step(step),
            UiCommand::DarkSite => {
                let Some((id, host)) = self.current().map(|t| (t.id, address::host(&t.url))) else { return };
                if host.is_empty() {
                    return;
                }
                let except = &mut self.store.data.settings.dark_except;
                if except.contains(&host) {
                    except.retain(|h| *h != host);
                } else {
                    except.push(host);
                }
                self.store.save();
                self.update_dark(id);
                self.sync();
            }
            UiCommand::Vpn => {
                if self.place.private {
                    self.notice("VPN включают в обычном окне, приватное возьмёт его оттуда");
                } else if self.store.data.settings.vpn {
                    self.store.data.settings.vpn = false;
                    self.store.save();
                    vpn::disconnect();
                    self.notice("VPN выключится после перезапуска Qenix");
                    self.sync();
                } else {
                    self.notice("Подключаю VPN, это займёт несколько секунд");
                    let proxy = self.proxy.clone();
                    std::thread::spawn(move || drop(proxy.send_event(Msg::Vpn(vpn::connect()))));
                }
            }
            UiCommand::NetCheck => self.check_net(),
            UiCommand::UpdateCheck => self.check_update(true),
            UiCommand::ChooseDefault => native::choose_default(),
            UiCommand::UpdateNow => self.install_update(None),
            UiCommand::UpdateFile { data } => match from_base64(&data) {
                Some(bytes) => self.install_update(Some(bytes)),
                None => self.notice("Этот файл прочитать не получилось"),
            },
            UiCommand::More => self.more_menu(),
            UiCommand::Split => self.key("split"),
            UiCommand::SplitAt { ratio } => {
                if let Some(split) = &mut self.split {
                    split.ratio = ratio.clamp(0.2, 0.8);
                }
                self.layout();
                self.sync();
            }
            UiCommand::Mixer { open } => {
                if open != self.mixer {
                    self.key("mixer");
                }
            }
            UiCommand::Mix { id, mix } => {
                self.keep_mix(id, mix);
            }
            UiCommand::MixScope { id, everywhere } => self.mix_scope(id, everywhere),
            UiCommand::MixPad { id, n } => {
                self.apply_mix(id);
                self.run(id, &format!("document[Symbol.for('iskra.mixer')]?.pad({n})"));
            }
            UiCommand::MixSeek { id, part } => {
                self.run(id, &format!("document[Symbol.for('iskra.player')]?.seek({})", part.clamp(0.0, 1.0)))
            }
            UiCommand::MixPlay { id } => self.run(id, TOGGLE_MEDIA),
            UiCommand::Ask { kind } => self.pick_text(&kind),
            UiCommand::Grab { url } => self.grab(self.active, &url),
            UiCommand::OpenProfile { id } => {
                if id != self.place.id || self.place.private {
                    self.place.launch(id, false, &[profiles::SHOW]);
                }
            }
            UiCommand::NewProfile { name } => {
                match profiles::create(&self.place, &name, &self.store.data.settings) {
                    Some(new) => drop(self.place.launch(new.id, false, &[profiles::SHOW])),
                    None => self.notice("Не получилось создать профиль"),
                }
                self.profiles_changed();
            }
            UiCommand::RenameProfile { id, name } => {
                profiles::rename(&self.place.root, id, &name);
                self.profiles_changed();
            }
            UiCommand::RemoveProfile { id } => {
                if id == self.place.id {
                    self.notice("Этот профиль сейчас открыт. Удали его из другого");
                } else if !profiles::remove(&self.place.root, id) {
                    self.notice("Сначала закрой окно этого профиля");
                }
                self.profiles_changed();
            }
            UiCommand::Private => self.key("private"),
            UiCommand::Wallpaper { data } => {
                if self.place.private {
                    return self.notice("Обои меняют в обычном окне");
                }
                let file = self.dir.join("wallpaper.jpg");
                let settings = &mut self.store.data.settings;
                match data.as_deref().map(from_base64) {
                    None => {
                        let _ = std::fs::remove_file(file);
                        settings.wallpaper = 0;
                    }
                    Some(Some(bytes)) if std::fs::write(&file, &bytes).is_ok() => settings.wallpaper += 1,
                    Some(_) => return self.notice("Не получилось сохранить картинку"),
                }
                self.store.save();
                self.sync();
            }
            UiCommand::Logins => {
                let Some(tab) = self.current() else { return };
                match self.vault.matching(&tab.url)[..] {
                    [only] => self.fill(only, false),
                    _ => self.set_panel(Some("logins".into())),
                }
            }
            UiCommand::ImportPasswords { csv } => {
                let text = match self.vault.import(&csv) {
                    Some((0, 0)) => "Новых паролей в файле нет".to_string(),
                    Some((added, updated)) => format!("Паролей добавлено: {added}, обновлено: {updated}. Теперь удали файл"),
                    None => "Это не похоже на файл с паролями".to_string(),
                };
                self.stale_logins = true;
                self.sync();
                self.notice(&text);
            }
            UiCommand::FillLogin { id } => {
                self.set_panel(None);
                self.fill(id, false);
                self.vault.prefer(id);
                self.stale_logins = true;
            }
            UiCommand::RemoveLogin { id } => {
                self.vault.remove(id);
                self.stale_logins = true;
                self.sync();
            }
            UiCommand::ClearLogins => {
                self.vault.clear();
                self.stale_logins = true;
                self.sync();
            }
            UiCommand::IslandPin => {
                if let Some(open) = &mut self.island_open {
                    open.pinned = !open.pinned;
                    open.next = Some(Instant::now());
                }
                self.sync();
            }
            UiCommand::Translate => {
                let Some(tab) = self.current().filter(|t| t.view.is_some()) else { return };
                if network::is_translated(&tab.url) {
                    let _ = tab.view.as_ref().unwrap().go_back();
                } else {
                    let (id, host) = (tab.id, address::host(&tab.url));
                    if tab.translating.is_none() {
                        self.tab_mut(id).unwrap().translating = Some((host, 0));
                    }
                    self.run_translate(id, false);
                    self.sync();
                }
            }
            UiCommand::ImportHistory => {
                let (found, failed) = import::history(&import_root());
                let text = match (found.is_empty(), failed) {
                    (true, 0) => "История других браузеров не найдена".to_string(),
                    (true, _) => "История занята. Закрой Chrome и другие браузеры и попробуй снова".to_string(),
                    _ => format!("Добавлено записей: {}", self.store.add_history(found)),
                };
                self.store.save();
                self.sync_history();
                self.notice(&text);
            }
            UiCommand::ExtensionsFolder => {
                let folder = self.dir.join("extensions");
                let _ = std::fs::create_dir_all(&folder);
                native::reveal(&folder);
            }
            UiCommand::Restart => {
                self.save_session();
                self.store.flush();
                if self.relaunch() {
                    self.exit = true;
                }
            }
            UiCommand::RevealDownload { id } => {
                if let Some(d) = self.downloads.iter().find(|d| d.id == id) {
                    native::reveal(&d.path);
                }
            }
            UiCommand::CancelDownload { id } => {
                if let Some(d) = self.downloads.iter().find(|d| d.id == id) {
                    native::cancel_download(&d.path);
                }
            }
            UiCommand::ClearDownloads => {
                self.downloads.retain(|d| d.state == "loading");
                self.stale_downloads = true;
                self.sync();
            }
            UiCommand::IslandOpen => {
                if let Some(id) = self.island {
                    self.select(id);
                }
            }
            UiCommand::IslandClose => {
                self.island = None;
                self.fold_island();
                self.sync();
            }
            UiCommand::SleepTab { id } => {
                if !self.visible(id) {
                    self.unload(id);
                }
            }
            UiCommand::KeepAwake { id } => {
                let Some(host) = self.tabs.iter().find(|t| t.id == id).map(|t| address::host(&t.url)) else { return };
                let list = &mut self.store.data.settings.keep_awake;
                if list.contains(&host) {
                    list.retain(|h| *h != host);
                } else if !host.is_empty() {
                    list.push(host);
                }
                self.store.save();
                self.policy_at = Some(Instant::now());
            }
            UiCommand::Ai { open } => {
                if open != self.ai.is_some() {
                    self.toggle_ai();
                }
            }
            UiCommand::AiToTab => {
                if let Some(url) = self.ai.take().and_then(|v| v.url().ok()) {
                    self.open_tab(url);
                }
            }
            UiCommand::Minimize => self.window.set_minimized(true),
            UiCommand::Maximize => self.window.set_maximized(!self.window.is_maximized()),
            UiCommand::Close => self.exit = true,
            UiCommand::Drag => drop(self.window.drag_window()),
            UiCommand::Resize { edge } => {
                let direction = match edge.as_str() {
                    "n" => ResizeDirection::North,
                    "s" => ResizeDirection::South,
                    "w" => ResizeDirection::West,
                    "e" => ResizeDirection::East,
                    "nw" => ResizeDirection::NorthWest,
                    "ne" => ResizeDirection::NorthEast,
                    "sw" => ResizeDirection::SouthWest,
                    "se" => ResizeDirection::SouthEast,
                    _ => return,
                };
                let _ = self.window.drag_resize_window(direction);
            }
        }
    }

    fn key(&mut self, what: &str) {
        let view = self.current().and_then(|t| t.view.as_ref());
        match what {
            "new" => self.new_tab(),
            "close" => self.close_by_hand(self.active),
            "pin" => self.toggle_pin(self.active),
            "reopen" => {
                if let Some(url) = self.closed.pop() {
                    self.open_tab(url);
                }
            }
            "next" => self.step(1),
            "prev" => self.step(-1),
            "address" => self.focus_address(),
            "reader" => {
                let settings = &self.store.data.settings;
                let look = if settings.theme == "light" { "light" } else { "dark" };
                let script = include_str!("reader.js").replace("__SIZE__", "19").replace("__LOOK__", look);
                if let Some(view) = view {
                    let _ = view.evaluate_script(&script);
                }
            }
            "back" => drop(view.map(WebView::go_back)),
            "forward" => drop(view.map(WebView::go_forward)),
            "ai" => self.toggle_ai(),
            "split" => {
                if self.pair().is_some() {
                    self.close_split();
                } else {
                    self.open_split(None);
                }
            }
            "mixer" => {
                self.mixer = !self.mixer;
                self.layout();
                self.sync();
            }
            "zoom0" => self.zoom_step(0),
            "private" => drop(self.place.launch(self.place.id, true, &[])),
            "files" | "profiles" | "history" | "bookmarks" | "settings" | "tasks" | "downloads" | "logins" | "commands" => self.set_panel(Some(what.into())),
            "bookmark" => {
                if let Some(tab) = self.current().filter(|t| !t.url.is_empty()) {
                    let title = if tab.title.is_empty() { &tab.url } else { &tab.title };
                    let (url, title) = (tab.url.clone(), title.clone());
                    self.store.toggle_bookmark(&url, &title);
                    self.store.save();
                    self.sync_bookmarks();
                }
            }
            "fullscreen" => {
                self.fullscreen = true;
                self.window.set_fullscreen(Some(Fullscreen::Borderless(None)));
                self.layout();
            }
            "windowed" => {
                self.leave_fullscreen();
                self.layout();
            }
            _ => {
                // tab1…tab8 по номеру, tab9 всегда последняя.
                if let Some(n) = what.strip_prefix("tab").and_then(|n| n.parse::<usize>().ok()) {
                    let tab = if n == 9 { self.tabs.last() } else { self.tabs.get(n.wrapping_sub(1)) };
                    if let Some(id) = tab.map(|t| t.id) {
                        self.select(id);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_steps() {
        assert_eq!((zoom_next(1.0, 1), zoom_next(1.0, -1), zoom_next(1.37, 0)), (1.1, 0.9, 1.0));
        assert_eq!((zoom_next(0.95, 1), zoom_next(5.0, 1), zoom_next(0.25, -1)), (1.0, 5.0, 0.25));
    }
}
