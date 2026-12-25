//! Блокировщик на открытом движке Brave: понимает правила адресов и правила скрытия блоков.
//! Списки EasyList, EasyPrivacy и RU AdList скачиваются с GitHub их авторов и обновляются сами.

use adblock::{
    lists::{FilterSet, ParseOptions},
    request::Request,
    Engine,
};
use std::{
    fs,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        RwLock,
    },
    time::{Duration, SystemTime},
};

const SOURCE: &str = "https://raw.githubusercontent.com/easylist/";
/// Каждая строка: папка, начало имени, продолжения имён.
const LISTS: &[(&str, &str, &[&str])] = &[
    (
        "easylist/master/easylist/",
        "easylist_",
        &[
            "adservers", "adservers_popup", "allowlist", "allowlist_dimensions", "allowlist_general_hide",
            "allowlist_popup", "general_block", "general_block_dimensions", "general_block_popup", "general_hide",
            "specific_block", "specific_block_popup", "specific_hide", "thirdparty", "thirdparty_popup",
        ],
    ),
    (
        "easylist/master/easyprivacy/",
        "easyprivacy_",
        &[
            "allowlist", "allowlist_international", "general", "specific", "specific_international", "thirdparty",
            "thirdparty_international", "trackingservers", "trackingservers_general",
            "trackingservers_international", "trackingservers_mining", "trackingservers_thirdparty",
        ],
    ),
    (
        "ruadlist/master/advblock/",
        "",
        &["adservers", "first_level", "general_block", "general_hide", "popup", "specific_block", "specific_hide", "thirdparty", "whitelist"],
    ),
];
const FRESH: Duration = Duration::from_secs(4 * 24 * 3600);

static ENGINE: RwLock<Option<Engine>> = RwLock::new(None);
static RULES: AtomicUsize = AtomicUsize::new(0);

pub fn count() -> usize {
    RULES.load(Ordering::Relaxed)
}

/// Готовит правила в отдельном потоке, запуск браузера их не ждёт.
pub fn start(dir: &Path, download: fn(&str, &Path) -> bool) {
    let (file, dir) = (dir.join("adblock.bin"), dir.to_path_buf());
    // Файл прошлых версий больше не нужен.
    let _ = fs::remove_file(dir.join("blocklist.bin"));
    let _ = std::thread::Builder::new().name("blocker".into()).spawn(move || {
        if !load(&file) {
            let simple: String = builtin().iter().map(|d| format!("||{d}^\n")).collect();
            RULES.store(builtin().len(), Ordering::Relaxed);
            install(build(vec![simple]));
        }
        let modified = fs::metadata(&file).and_then(|m| m.modified()).ok();
        if modified.and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|age| age < FRESH) {
            return;
        }
        // Если правил ещё нет, скачиваем сразу, а обновление может подождать запуска вкладок.
        if modified.is_some() {
            std::thread::sleep(Duration::from_secs(20));
        }
        let mut texts = vec![];
        for (folder, prefix, names) in LISTS {
            for name in *names {
                let url = format!("{SOURCE}{folder}{prefix}{name}.txt");
                let part = dir.join("adblock.part");
                let ok = download(&url, &part);
                let text = fs::read(&part).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
                let _ = fs::remove_file(&part);
                if ok {
                    texts.push(text);
                } else {
                    eprintln!("список не скачался: {url}");
                }
            }
        }
        // Половина списков хуже старых целых: исключения лежат в отдельных файлах.
        let expected: usize = LISTS.iter().map(|l| l.2.len()).sum();
        let rules = texts.iter().flat_map(|t| t.lines()).filter(|l| !l.is_empty() && !l.starts_with(['!', '['])).count();
        if texts.len() < expected || rules < 20_000 {
            return;
        }
        let engine = build(texts);
        let mut bytes = (rules as u64).to_le_bytes().to_vec();
        bytes.extend(engine.serialize());
        let tmp = file.with_extension("tmp");
        let _ = fs::write(&tmp, bytes).and_then(|_| fs::rename(&tmp, &file));
        RULES.store(rules, Ordering::Relaxed);
        // Прочитанный с диска движок занимает меньше памяти, чем только что собранный.
        if !load(&file) {
            install(engine);
        }
    });
}

fn build(texts: Vec<String>) -> Engine {
    let mut set = FilterSet::new(false);
    for text in texts {
        set.add_filter_list(text, ParseOptions::default());
    }
    Engine::new_with_filter_set(set)
}

fn load(file: &Path) -> bool {
    let Ok(bytes) = fs::read(file) else { return false };
    let Some((head, body)) = bytes.split_at_checked(8) else { return false };
    let mut engine = Engine::default();
    if engine.deserialize(body).is_err() {
        return false;
    }
    RULES.store(u64::from_le_bytes(head.try_into().unwrap()) as usize, Ordering::Relaxed);
    install(engine);
    true
}

fn install(engine: Engine) {
    if let Ok(mut current) = ENGINE.write() {
        *current = Some(engine);
    }
}

pub fn builtin() -> Vec<&'static str> {
    include_str!("blocklist.txt").lines().map(str::trim).filter(|d| !d.is_empty()).collect()
}

/// `page` это адрес открытой страницы, `kind` вид запроса: script, xmlhttprequest, sub_frame и так далее.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_blocked(url: &str, page: &str, kind: &str) -> bool {
    let Ok(request) = Request::new(url, page, kind, "GET") else { return false };
    ENGINE.read().is_ok_and(|e| e.as_ref().is_some_and(|e| e.check_network_request(&request).should_block()))
}

/// Что скрыть на странице. Правила для всех сайтов отбираются по классам и id, которые на ней
/// действительно есть: грузить в каждую вкладку все 20 тысяч было бы расточительно.
pub struct Hide {
    pub selectors: Vec<String>,
    /// Общие правила на этом сайте не нужны, искать классы незачем.
    pub done: bool,
}

pub fn hide(page: &str, classes: &[String], ids: &[String]) -> Hide {
    let guard = ENGINE.read();
    let Some(engine) = guard.as_ref().ok().and_then(|e| e.as_ref()) else {
        return Hide { selectors: vec![], done: false };
    };
    let own = engine.url_cosmetic_resources(page);
    let selectors = if classes.is_empty() && ids.is_empty() {
        own.hide_selectors.into_iter().collect()
    } else if own.generichide {
        vec![]
    } else {
        engine.hidden_class_id_selectors(classes, ids, &own.exceptions)
    };
    Hide { selectors, done: own.generichide }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_follows_rules() {
        let text = "||ads.com^\n||cdn.net^$third-party\n/banner/*$script\n@@||good.org/banner/$script\nnews.org##.promo\n##.ad-box\n###top-ad\nclean.org#@#.ad-box\n";
        install(build(vec![text.to_string()]));
        assert!(is_blocked("https://x.ads.com/a.js", "https://news.org/", "script"));
        assert!(is_blocked("https://cdn.net/a.js", "https://news.org/", "script"));
        assert!(!is_blocked("https://cdn.net/a.js", "https://www.cdn.net/", "script"));
        assert!(!is_blocked("https://notads.com/a.js", "https://news.org/", "script"));
        assert!(is_blocked("https://site.org/banner/1.js", "https://site.org/", "script"));
        assert!(!is_blocked("https://good.org/banner/1.js", "https://good.org/", "script"));
        assert!(hide("https://news.org/", &[], &[]).selectors.contains(&".promo".to_string()));
        assert!(!hide("https://other.org/", &[], &[]).selectors.contains(&".promo".to_string()));
        let (classes, ids) = (["ad-box".to_string(), "text".to_string()], ["top-ad".to_string()]);
        assert_eq!(hide("https://other.org/", &classes, &ids).selectors.len(), 2);
        assert_eq!(hide("https://clean.org/", &classes, &[]).selectors.len(), 0);
    }
}
