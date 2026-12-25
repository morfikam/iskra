//! Перенос закладок и истории из браузеров на основе Chromium.
//! Закладки у них лежат в JSON, история в базе SQLite.

use crate::store::Page;
use serde_json::Value;
use std::{fs, path::Path};

const BROWSERS: &[&str] = &[
    "Google/Chrome/User Data",
    "Microsoft/Edge/User Data",
    "BraveSoftware/Brave-Browser/User Data",
    "Yandex/YandexBrowser/User Data",
    "Vivaldi/User Data",
];

/// Пары (адрес, название) из всех профилей всех найденных браузеров.
pub fn bookmarks(root: &Path) -> Vec<(String, String)> {
    let mut found = vec![];
    for browser in BROWSERS {
        let Ok(profiles) = fs::read_dir(root.join(browser)) else { continue };
        for profile in profiles.flatten() {
            let Ok(bytes) = fs::read(profile.path().join("Bookmarks")) else { continue };
            if let Ok(json) = serde_json::from_slice::<Value>(&bytes) {
                if let Some(roots) = json["roots"].as_object() {
                    roots.values().for_each(|node| collect(node, &mut found));
                }
            }
        }
    }
    found
}

/// Последние посещения из всех профилей и число баз, которые не удалось прочитать.
pub fn history(root: &Path) -> (Vec<Page>, usize) {
    let (mut found, mut failed) = (vec![], 0);
    for browser in BROWSERS {
        let Ok(profiles) = fs::read_dir(root.join(browser)) else { continue };
        for profile in profiles.flatten() {
            let source = profile.path().join("History");
            if !source.exists() {
                continue;
            }
            // Читаем копию: в оригинал в это время может писать сам браузер.
            let copy = std::env::temp_dir().join(format!("iskra-history-{}.db", std::process::id()));
            let pages = fs::copy(&source, &copy).ok().and_then(|_| sqlite::visits(&copy));
            let _ = fs::remove_file(&copy);
            match pages {
                Some(pages) => found.extend(pages),
                None => failed += 1,
            }
        }
    }
    (found, failed)
}

/// В Windows 10 и 11 SQLite есть в самой системе, поэтому своя копия не нужна.
/// Библиотека загружается только на время переноса: если её нет, не сработает лишь он.
mod sqlite {
    use crate::store::Page;
    use std::{
        ffi::{c_char, c_int, c_void, CStr, CString},
        path::Path,
        ptr::null_mut,
    };

    type Handle = *mut c_void;

    struct Api {
        open: unsafe extern "C" fn(*const c_char, *mut Handle, c_int, *const c_char) -> c_int,
        prepare: unsafe extern "C" fn(Handle, *const c_char, c_int, *mut Handle, *mut *const c_char) -> c_int,
        step: unsafe extern "C" fn(Handle) -> c_int,
        text: unsafe extern "C" fn(Handle, c_int) -> *const c_char,
        int64: unsafe extern "C" fn(Handle, c_int) -> i64,
        finalize: unsafe extern "C" fn(Handle) -> c_int,
        close: unsafe extern "C" fn(Handle) -> c_int,
    }

    #[cfg(windows)]
    fn load() -> Option<Api> {
        use std::mem::transmute;
        use windows::{
            core::{s, w},
            Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        };
        unsafe {
            // Только из системной папки, чтобы никто не подложил свою библиотеку рядом с программой.
            let library = LoadLibraryExW(w!("winsqlite3.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let find = |name| GetProcAddress(library, name).map(|f| f as *const ());
            Some(Api {
                open: transmute(find(s!("sqlite3_open_v2"))?),
                prepare: transmute(find(s!("sqlite3_prepare_v2"))?),
                step: transmute(find(s!("sqlite3_step"))?),
                text: transmute(find(s!("sqlite3_column_text"))?),
                int64: transmute(find(s!("sqlite3_column_int64"))?),
                finalize: transmute(find(s!("sqlite3_finalize"))?),
                close: transmute(find(s!("sqlite3_close"))?),
            })
        }
    }

    #[cfg(not(windows))]
    fn load() -> Option<Api> {
        #[link(name = "sqlite3")]
        extern "C" {
            fn sqlite3_open_v2(path: *const c_char, db: *mut Handle, flags: c_int, vfs: *const c_char) -> c_int;
            fn sqlite3_prepare_v2(db: Handle, sql: *const c_char, len: c_int, out: *mut Handle, tail: *mut *const c_char) -> c_int;
            fn sqlite3_step(statement: Handle) -> c_int;
            fn sqlite3_column_text(statement: Handle, column: c_int) -> *const c_char;
            fn sqlite3_column_int64(statement: Handle, column: c_int) -> i64;
            fn sqlite3_finalize(statement: Handle) -> c_int;
            fn sqlite3_close(db: Handle) -> c_int;
        }
        Some(Api {
            open: sqlite3_open_v2,
            prepare: sqlite3_prepare_v2,
            step: sqlite3_step,
            text: sqlite3_column_text,
            int64: sqlite3_column_int64,
            finalize: sqlite3_finalize,
            close: sqlite3_close,
        })
    }

    pub fn visits(file: &Path) -> Option<Vec<Page>> {
        const READ_ONLY: c_int = 1;
        const ROW: c_int = 100;
        const DONE: c_int = 101;
        let api = load()?;
        let path = CString::new(file.to_str()?).ok()?;
        let sql = c"SELECT url, title, last_visit_time FROM urls WHERE hidden = 0 AND url LIKE 'http%' \
                    ORDER BY last_visit_time DESC LIMIT 4000";
        let mut pages = vec![];
        unsafe {
            let (mut db, mut statement) = (null_mut(), null_mut());
            let mut state = (api.open)(path.as_ptr(), &mut db, READ_ONLY, std::ptr::null());
            if state == 0 {
                state = (api.prepare)(db, sql.as_ptr(), -1, &mut statement, null_mut());
            }
            if state == 0 {
                let text = |column| {
                    let pointer = (api.text)(statement, column);
                    if pointer.is_null() { String::new() } else { CStr::from_ptr(pointer).to_string_lossy().into_owned() }
                };
                loop {
                    state = (api.step)(statement);
                    if state != ROW {
                        break;
                    }
                    // Chromium считает микросекунды с 1601 года.
                    let at = ((api.int64)(statement, 2) / 1_000_000 - 11_644_473_600).max(0) as u64;
                    pages.push(Page { url: text(0), title: text(1), at, group: None, pinned: false });
                }
            }
            (api.finalize)(statement);
            (api.close)(db);
            (state == DONE).then_some(pages)
        }
    }
}

fn collect(node: &Value, found: &mut Vec<(String, String)>) {
    if let Some(url) = node["url"].as_str() {
        if url.starts_with("http://") || url.starts_with("https://") {
            found.push((url.into(), node["name"].as_str().unwrap_or("").into()));
        }
    }
    for child in node["children"].as_array().into_iter().flatten() {
        collect(child, found);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_nested_folders() {
        let root = std::env::temp_dir().join(format!("iskra-import-{}", std::process::id()));
        let profile = root.join("Google/Chrome/User Data/Default");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(
            profile.join("Bookmarks"),
            r#"{"roots":{"bookmark_bar":{"children":[{"url":"https://a.b/","name":"А"},
               {"children":[{"url":"https://c.d/","name":"В"},{"url":"chrome://x","name":"нет"}]}]}}}"#,
        )
        .unwrap();
        let found = super::bookmarks(&root);
        assert_eq!(super::history(&root).0.len(), 0);
        assert_eq!(found.len(), 2);
        assert_eq!(found[1], ("https://c.d/".into(), "В".into()));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Проверка готовой базы: ISKRA_HISTORY=папка с Google/Chrome/User Data
    #[test]
    fn reads_given_history() {
        let Some(root) = std::env::var_os("ISKRA_HISTORY") else { return };
        let (found, failed) = super::history(std::path::Path::new(&root));
        assert_eq!((found.len(), failed), (2, 0));
        assert_eq!(found[0].title, "Вікіпедія");
    }

    #[cfg(not(windows))]
    #[test]
    fn reads_chrome_history() {
        let root = std::env::temp_dir().join(format!("iskra-history-test-{}", std::process::id()));
        let profile = root.join("Google/Chrome/User Data/Профиль 1");
        std::fs::create_dir_all(&profile).unwrap();
        let sql = "CREATE TABLE urls(id INTEGER PRIMARY KEY, url TEXT, title TEXT, last_visit_time INTEGER, hidden INTEGER);
            INSERT INTO urls VALUES(1,'https://a.ua/','Київ',13442673600000000,0),(2,'https://hidden/','',13442673600000000,1),(3,'chrome://x/','',13442673600000000,0);";
        let ok = std::process::Command::new("sqlite3").arg(profile.join("History")).arg(sql).status().unwrap();
        assert!(ok.success());
        std::fs::create_dir_all(root.join("Vivaldi/User Data/Default")).unwrap();
        std::fs::write(root.join("Vivaldi/User Data/Default/History"), "не база").unwrap();
        let (found, failed) = super::history(&root);
        assert_eq!((found.len(), failed), (1, 1));
        assert_eq!((found[0].title.as_str(), found[0].at), ("Київ", 1_798_200_000));
        std::fs::remove_dir_all(root).unwrap();
    }
}
