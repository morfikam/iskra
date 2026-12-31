//! Всё, что переживает перезапуск: закладки, история, открытые вкладки, поисковик.

use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::Path,
    sync::mpsc::{channel, Sender},
    thread::JoinHandle,
    time::{SystemTime, UNIX_EPOCH},
};

const HISTORY_LIMIT: usize = 5000;

#[derive(Clone, Serialize, Deserialize)]
pub struct Page {
    pub url: String,
    pub title: String,
    /// Время в секундах Unix.
    #[serde(default)]
    pub at: u64,
    /// Группа, только у вкладок сессии.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
    /// Закреплена, только у вкладок сессии.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Group {
    pub id: u32,
    pub name: String,
    /// Номер цвета из палитры интерфейса.
    pub color: u8,
    pub collapsed: bool,
    /// Стоит слева и занимает мало места.
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub engine: String,
    /// one, two или side.
    pub layout: String,
    pub theme: String,
    pub ai: String,
    /// Открывать ответ ИИ рядом с каждым поиском.
    pub ai_on_search: bool,
    /// Через сколько минут засыпают неактивные вкладки. 0 выключает.
    pub sleep_minutes: u32,
    pub block_ads: bool,
    /// Сайты, на которых блокировка выключена.
    pub allowed_sites: Vec<String>,
    /// max, balanced, memory или game.
    pub mode: String,
    /// Включать игровой режим, когда запущена полноэкранная программа.
    pub auto_game: bool,
    /// Сайты, которые нельзя ни замораживать, ни выгружать.
    pub keep_awake: Vec<String>,
    /// Язык перевода страниц.
    pub language: String,
    pub proxy: String,
    pub proxy_on: bool,
    /// Код из network::AGENTS, пустая строка означает обычный.
    pub agent: String,
    /// Движок предлагает сохранить пароль после входа.
    pub save_passwords: bool,
    /// Расширения Chrome из папки extensions.
    pub extensions: bool,
    /// Затемнять светлые сайты.
    pub dark_sites: bool,
    /// Сайты, для которых выбрано обратное.
    pub dark_except: Vec<String>,
    /// Цвета своей темы, вида #aabbcc.
    pub own_base: String,
    pub own_accent: String,
    /// Остальные цвета. Пустая строка: Qenix подбирает сам.
    pub own_bar: String,
    pub own_field: String,
    pub own_ink: String,
    /// Скругление углов, % от обычного.
    pub round: u8,
    /// Номер картинки на стартовой странице, 0 означает, что её нет.
    pub wallpaper: u64,
    /// Насколько затемнить картинку, %.
    pub wallpaper_dim: u8,
    pub vpn: bool,
    /// Показывать островок с музыкой и видео.
    pub island: bool,
    /// Значки справа сверху, коды из ui.html.
    pub bar: Vec<String>,
    /// Показывать музыку в статусе Discord. Его видят другие, поэтому включает сам пользователь.
    pub discord: bool,
    /// Искать новые версии самостоятельно.
    pub auto_update: bool,
    /// Подставлять перенесённые пароли без нажатия на ключик.
    pub fill_passwords: bool,
    /// Обычная рамка Windows вместо своей.
    pub system_frame: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            engine: "google".into(),
            layout: "one".into(),
            theme: "ash".into(),
            ai: "google".into(),
            ai_on_search: false,
            sleep_minutes: 15,
            block_ads: true,
            allowed_sites: vec![],
            mode: "balanced".into(),
            auto_game: true,
            keep_awake: vec![],
            language: "ru".into(),
            proxy: String::new(),
            proxy_on: false,
            agent: String::new(),
            save_passwords: true,
            extensions: false,
            dark_sites: false,
            dark_except: vec![],
            own_base: "#1b2430".into(),
            own_accent: "#ffb347".into(),
            own_bar: String::new(),
            own_field: String::new(),
            own_ink: String::new(),
            round: 100,
            wallpaper: 0,
            wallpaper_dim: 35,
            vpn: false,
            island: true,
            bar: ["star", "history", "downloads", "mixer", "split", "ai"].map(String::from).into(),
            discord: false,
            auto_update: true,
            fill_passwords: true,
            system_frame: false,
        }
    }
}

/// Положение ручек эквалайзера. Усиление в децибелах, остальное от 0 до 1, фильтр от -1 до 1.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Mix {
    pub on: bool,
    pub bass: f64,
    pub mid: f64,
    pub high: f64,
    pub gain: f64,
    pub volume: f64,
    pub filter: f64,
    pub fx: String,
    pub fx_on: bool,
    pub x: f64,
    pub y: f64,
}

impl Default for Mix {
    fn default() -> Self {
        let zero = 0.0;
        Self { on: false, bass: zero, mid: zero, high: zero, gain: zero, volume: 1.0, filter: zero, fx: "slicer".into(), fx_on: false, x: 0.5, y: 0.7 }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub settings: Settings,
    pub bookmarks: Vec<Page>,
    /// Новые записи в конце.
    pub history: Vec<Page>,
    pub session: Vec<Page>,
    pub groups: Vec<Group>,
    pub active: usize,
    /// Эквалайзер: общий и сайты, для которых выбран свой.
    pub own_mixes: std::collections::BTreeMap<String, Mix>,
    pub last_mix: Mix,
    /// Масштаб сайтов, где он не 100%.
    pub zooms: std::collections::BTreeMap<String, f64>,
}

pub struct Store {
    pub data: Data,
    changed: bool,
    writer: Option<(Sender<Vec<u8>>, JoinHandle<()>)>,
}

impl Store {
    pub fn open(dir: &Path) -> Self {
        let _ = fs::create_dir_all(dir);
        let path = dir.join("data.json");
        let data = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                // Повреждённый файл не затираем, а откладываем в сторону.
                let _ = fs::rename(&path, dir.join("data.broken.json"));
                Data::default()
            }),
            Err(_) => Data::default(),
        };
        // Диск может тормозить, поэтому пишет отдельный поток. Спит, пока писать нечего.
        let (sender, jobs) = channel::<Vec<u8>>();
        let thread = std::thread::spawn(move || {
            while let Ok(mut bytes) = jobs.recv() {
                // Если накопилось несколько версий, нужна только последняя.
                while let Ok(newer) = jobs.try_recv() {
                    bytes = newer;
                }
                write(&path, &bytes);
            }
        });
        Self { data, changed: false, writer: Some((sender, thread)) }
    }

    /// Хранилище приватного окна: живёт только в памяти и на диск не пишет ничего.
    /// Настройки и закладки видны из профиля, остальное пустое.
    pub fn temporary(from: &Path) -> Self {
        let known: Data = fs::read(from.join("data.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let data = Data { settings: known.settings, bookmarks: known.bookmarks, own_mixes: known.own_mixes, last_mix: known.last_mix, zooms: known.zooms, ..Default::default() };
        Self { data, changed: false, writer: None }
    }

    /// Отмечает, что данные изменились. На диск они попадут при ближайшем `flush`.
    pub fn save(&mut self) {
        self.changed = true;
    }

    pub fn has_changes(&self) -> bool {
        self.changed
    }

    pub fn flush(&mut self) {
        if std::mem::take(&mut self.changed) {
            if let (Some((writer, _)), Ok(bytes)) = (&self.writer, serde_json::to_vec(&self.data)) {
                let _ = writer.send(bytes);
            }
        }
    }

    /// Дописывает всё и дожидается потока записи.
    pub fn close(&mut self) {
        self.flush();
        if let Some((sender, thread)) = self.writer.take() {
            drop(sender);
            let _ = thread.join();
        }
    }

    pub fn visit(&mut self, url: &str, title: &str) {
        let at = now();
        match self.data.history.last_mut() {
            Some(last) if last.url == url => {
                last.at = at;
                if !title.is_empty() {
                    last.title = title.into();
                }
            }
            _ => self.data.history.push(Page { url: url.into(), title: title.into(), at, group: None, pinned: false }),
        }
        let extra = self.data.history.len().saturating_sub(HISTORY_LIMIT);
        self.data.history.drain(..extra);
    }

    /// Заголовок часто приходит позже адреса.
    pub fn retitle(&mut self, url: &str, title: &str) {
        if let Some(page) = self.data.history.iter_mut().rev().take(50).find(|p| p.url == url) {
            page.title = title.into();
        }
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.data.bookmarks.iter().any(|p| p.url == url)
    }

    /// Вливает чужую историю в свою по времени. Возвращает, сколько записей добавилось.
    pub fn add_history(&mut self, pages: Vec<Page>) -> usize {
        let known: std::collections::HashSet<(String, u64)> =
            self.data.history.iter().map(|p| (p.url.clone(), p.at)).collect();
        let before = self.data.history.len();
        self.data.history.extend(pages.into_iter().filter(|p| !known.contains(&(p.url.clone(), p.at))));
        let added = self.data.history.len() - before;
        self.data.history.sort_by_key(|p| p.at);
        let extra = self.data.history.len().saturating_sub(HISTORY_LIMIT);
        self.data.history.drain(..extra);
        added
    }

    /// Возвращает, сколько закладок оказалось новыми.
    pub fn add_bookmarks(&mut self, pages: Vec<(String, String)>) -> usize {
        let mut known: std::collections::HashSet<String> =
            self.data.bookmarks.iter().map(|p| p.url.clone()).collect();
        let before = known.len();
        for (url, title) in pages {
            if known.insert(url.clone()) {
                self.data.bookmarks.push(Page { url, title, at: now(), group: None, pinned: false });
            }
        }
        known.len() - before
    }

    pub fn toggle_bookmark(&mut self, url: &str, title: &str) {
        if self.is_bookmarked(url) {
            self.data.bookmarks.retain(|p| p.url != url);
        } else {
            self.data.bookmarks.push(Page { url: url.into(), title: title.into(), at: now(), group: None, pinned: false });
        }
    }
}

/// Пишем во временный файл и переименовываем, чтобы сбой не испортил данные.
fn write(path: &Path, bytes: &[u8]) {
    let tmp = path.with_extension("tmp");
    if let Err(error) = fs::write(&tmp, bytes).and_then(|_| fs::rename(&tmp, path)) {
        eprintln!("не удалось сохранить данные: {error}");
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_store_writes_nothing() {
        let dir = std::env::temp_dir().join(format!("iskra-secret-{}", std::process::id()));
        let mut open = Store::open(&dir);
        open.visit("https://known/", "");
        open.toggle_bookmark("https://mark/", "M");
        open.save();
        open.close();
        let before = fs::read(dir.join("data.json")).unwrap();
        let mut secret = Store::temporary(&dir);
        assert!(secret.data.history.is_empty() && secret.is_bookmarked("https://mark/"));
        secret.visit("https://secret/", "");
        secret.save();
        secret.close();
        assert_eq!(fs::read(dir.join("data.json")).unwrap(), before);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn roundtrip_and_limits() {
        let dir = std::env::temp_dir().join(format!("iskra-test-{}", std::process::id()));
        let mut store = Store::open(&dir);
        store.visit("https://a/", "");
        store.visit("https://a/", "A");
        assert_eq!(store.data.history.len(), 1);
        for i in 0..HISTORY_LIMIT + 5 {
            store.visit(&format!("https://{i}/"), "");
        }
        assert_eq!(store.data.history.len(), HISTORY_LIMIT);
        store.toggle_bookmark("https://a/", "A");
        assert!(store.is_bookmarked("https://a/"));
        store.save();
        store.close();
        let again = Store::open(&dir);
        assert!(again.is_bookmarked("https://a/"));
        fs::write(dir.join("data.json"), "{broken").unwrap();
        assert!(Store::open(&dir).data.bookmarks.is_empty());
        assert!(dir.join("data.broken.json").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
