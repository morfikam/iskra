//! Обновление Искры: из релизов на GitHub или из скачанного архива.
//! Работающую программу Windows не даёт перезаписать, но даёт переименовать, на этом всё и держится.

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Откуда берутся обновления, если в настройках не вписано другое.
const HOME: &str = "morfikam/iskra";
const ARCHIVE: &str = "iskra-browser.zip";
/// Что заменяем. Остальное из архива (исходники) для работы не нужно.
const FILES: [&str; 4] = ["WebView2Loader.dll", "iskra-bench.exe", "README.md", "iskra.exe"];
const LIMIT: u64 = 200 << 20;

static EXE: OnceLock<PathBuf> = OnceLock::new();

/// Запоминает, где лежит программа: после обновления старый файл называется иначе.
pub fn remember_exe() {
    if let Ok(path) = std::env::current_exe() {
        let _ = EXE.set(path);
    }
}

pub fn exe() -> Option<PathBuf> {
    EXE.get().cloned().or_else(|| std::env::current_exe().ok())
}

/// Найденная новая версия.
#[derive(Clone, Serialize, Debug, PartialEq)]
pub struct Found {
    pub version: String,
    /// Что изменилось, со страницы релиза.
    pub notes: String,
    #[serde(skip)]
    pub url: String,
    #[serde(skip)]
    pub sha256: Option<String>,
}

/// Принимает `ник/проект` или ссылку на GitHub.
pub fn repository(text: &str) -> Option<String> {
    let text = text.trim().trim_end_matches('/');
    let text = if text.is_empty() { HOME } else { text };
    let text = text.strip_prefix("https://").or(text.strip_prefix("http://")).unwrap_or(text);
    let text = text.strip_prefix("www.").unwrap_or(text);
    let mut parts = text.strip_prefix("github.com/").unwrap_or(text).split('/');
    let (owner, name) = (parts.next()?, parts.next()?.trim_end_matches(".git"));
    let good = |s: &str| !s.is_empty() && s.len() <= 100 && !s.starts_with('.') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    (good(owner) && !owner.contains('.') && good(name)).then(|| format!("{owner}/{name}"))
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.trim().trim_start_matches(['v', 'V']).split('.').map(|p| p.parse().ok());
    let all = [parts.next()??, parts.next().unwrap_or(Some(0))?, parts.next().unwrap_or(Some(0))?];
    parts.next().is_none().then_some(all)
}

pub fn is_newer(version: &str, than: &str) -> bool {
    matches!((numbers(version), numbers(than)), (Some(a), Some(b)) if a > b)
}

/// Разбирает ответ GitHub о последнем релизе. Ошибка: это вообще не такой ответ.
fn parse(json: &str, repository: &str) -> Result<Option<Found>, ()> {
    let data: serde_json::Value = serde_json::from_str(json).map_err(|_| ())?;
    let tag = data["tag_name"].as_str().ok_or(())?;
    if !is_newer(tag, VERSION) {
        return Ok(None);
    }
    let Some(file) = data["assets"].as_array().and_then(|a| a.iter().find(|f| f["name"] == ARCHIVE)) else { return Ok(None) };
    let url = file["browser_download_url"].as_str().unwrap_or_default();
    // Чужую ссылку не берём, даже если она оказалась в ответе.
    let home = format!("https://github.com/{repository}/releases/download/");
    if !url.get(..home.len()).is_some_and(|start| start.eq_ignore_ascii_case(&home)) {
        return Err(());
    }
    Ok(Some(Found {
        version: tag.trim_start_matches(['v', 'V']).into(),
        notes: data["body"].as_str().unwrap_or_default().trim().chars().take(600).collect(),
        url: url.into(),
        sha256: file["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_lowercase),
    }))
}

fn source(repository: &str) -> String {
    // Подмена адреса нужна для проверок, в готовой программе её нет.
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("ISKRA_UPDATE") {
        return url;
    }
    format!("https://api.github.com/repos/{repository}/releases/latest")
}

/// Есть ли версия новее. `Err`: проверить не получилось.
pub fn check(dir: &Path, repository: &str) -> Result<Option<Found>, ()> {
    let _ = std::fs::create_dir_all(dir);
    let file = dir.join(format!("latest-{}.json", std::process::id()));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // Время в адресе, иначе Windows может отдать старый ответ из своего кэша.
    let done = crate::native::download(&format!("{}?t={now}", source(repository)), &file);
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let _ = std::fs::remove_file(file);
    if done { parse(&text, repository) } else { Err(()) }
}

/// Скачивает архив и сверяет его с тем, что GitHub записал при загрузке.
pub fn fetch(dir: &Path, found: &Found) -> Result<Vec<u8>, &'static str> {
    let _ = std::fs::create_dir_all(dir);
    let file = dir.join(format!("new-{}.zip", std::process::id()));
    let done = crate::native::download(&found.url, &file);
    let bytes = std::fs::read(&file).unwrap_or_default();
    let _ = std::fs::remove_file(file);
    if !done || bytes.is_empty() {
        return Err("Обновление не скачалось. Проверь интернет и попробуй ещё раз");
    }
    if let Some(wanted) = &found.sha256 {
        let got: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        if got != *wanted {
            return Err("Файл обновления повреждён, не ставлю его");
        }
    }
    Ok(bytes)
}

/// Достаёт из архива новую программу и её версию.
fn unpack(bytes: &[u8]) -> Result<(String, Vec<(&'static str, Vec<u8>)>), &'static str> {
    const WRONG: &str = "Это не архив Искры";
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| WRONG)?;
    let mut read = |name: &str| -> Option<Vec<u8>> {
        let file = archive.by_name(&format!("iskra/{name}")).ok()?;
        let mut out = vec![];
        file.take(LIMIT).read_to_end(&mut out).ok()?;
        Some(out)
    };
    let about = String::from_utf8(read("Cargo.toml").ok_or(WRONG)?).map_err(|_| WRONG)?;
    let version = about.lines().find_map(|l| l.strip_prefix("version = \"")?.strip_suffix('"')).ok_or(WRONG)?.to_string();
    let files: Vec<_> = FILES.iter().filter_map(|name| Some((*name, read(name)?))).collect();
    let whole = |name: &str| files.iter().any(|(n, b)| *n == name && b.len() > 1000 && b.starts_with(b"MZ"));
    if numbers(&version).is_none() || !whole("iskra.exe") || !whole("WebView2Loader.dll") {
        return Err(WRONG);
    }
    Ok((version, files))
}

/// Свободное имя для старого файла: прошлый `.old` может быть ещё занят другим окном.
fn aside(file: &Path) -> PathBuf {
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    (0..).map(|n| file.with_file_name(format!("{name}.{n}.old"))).find(|p| !p.exists() || std::fs::remove_file(p).is_ok()).unwrap()
}

fn replace(folder: &Path, files: &[(&str, Vec<u8>)]) -> std::io::Result<()> {
    // Сначала пишем всё новое рядом. Если не хватит места или прав, старая программа не пострадает.
    let mut steps = vec![];
    for (name, bytes) in files {
        let (target, new) = (folder.join(name), folder.join(format!("{name}.new")));
        if let Err(error) = std::fs::write(&new, bytes) {
            for (_, new) in &steps {
                let _ = std::fs::remove_file(new);
            }
            let _ = std::fs::remove_file(new);
            return Err(error);
        }
        steps.push((target, new));
    }
    let mut moved: Vec<(PathBuf, Option<PathBuf>)> = vec![];
    let mut result = Ok(());
    for (target, new) in &steps {
        let old = target.exists().then(|| aside(target));
        result = old.as_ref().map_or(Ok(()), |old| std::fs::rename(target, old));
        if result.is_ok() {
            moved.push((target.clone(), old));
            result = std::fs::rename(new, target);
        }
        if result.is_err() {
            break;
        }
    }
    if result.is_err() {
        // Возвращаем всё как было.
        for (target, old) in moved.into_iter().rev() {
            let _ = std::fs::remove_file(&target);
            if let Some(old) = old {
                let _ = std::fs::rename(old, target);
            }
        }
        for (_, new) in &steps {
            let _ = std::fs::remove_file(new);
        }
    }
    result
}

/// Ставит программу из архива. Возвращает версию, работать она начнёт после перезапуска.
pub fn install(bytes: &[u8]) -> Result<String, String> {
    let exe = exe().ok_or("Не нашёл, где лежит Искра")?;
    let folder = exe.parent().unwrap_or(Path::new("."));
    let version = install_to(folder, bytes, VERSION)?;
    if installed() {
        crate::native::note_version(&version);
    }
    Ok(version)
}

fn install_to(folder: &Path, bytes: &[u8], current: &str) -> Result<String, String> {
    let (version, files) = unpack(bytes)?;
    if !is_newer(&version, current) {
        return Err(if numbers(&version) == numbers(current) {
            format!("Версия {version} уже стоит")
        } else {
            format!("В архиве версия {version}, она старее твоей")
        });
    }
    replace(folder, &files).map_err(|_| "Не получилось заменить файлы. Перенеси папку Искры, например, на рабочий стол".to_string())?;
    Ok(version)
}

/// Поставлена ли Искра установщиком, а не просто распакована.
pub fn installed() -> bool {
    exe().is_some_and(|e| e.with_file_name("uninstall.exe").exists())
}

/// Убирает файлы прошлой версии. Вызывается, когда новая уже запустилась.
pub fn tidy() {
    let Some(folder) = exe().and_then(|e| e.parent().map(Path::to_path_buf)) else { return };
    std::thread::spawn(move || {
        for name in FILES {
            for n in 0..10 {
                let _ = std::fs::remove_file(folder.join(format!("{name}.{n}.old")));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn archive(version: &str, exe: &[u8]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
        let toml = format!("[package]\nname = \"iskra\"\nversion = \"{version}\"\n");
        for (name, bytes) in [("Cargo.toml", toml.as_bytes()), ("iskra.exe", exe), ("WebView2Loader.dll", exe), ("src/main.rs", b"x")] {
            zip.start_file(format!("iskra/{name}"), zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn versions_and_addresses() {
        assert!(is_newer("v0.10.0", "0.9.9") && is_newer("1.0", "0.99.99") && !is_newer("0.9.3", "0.9.3"));
        assert!(!is_newer("0.9.4-beta", "0.9.3") && !is_newer("", "0.9.3"));
        assert_eq!(repository("https://github.com/Some-one/iskra.git/").as_deref(), Some("Some-one/iskra"));
        assert_eq!(repository(" me/iskra ").as_deref(), Some("me/iskra"));
        assert_eq!(repository(" ").as_deref(), Some(HOME));
        for bad in ["iskra", "a b/c", "../x", "https://evil.com/a/b?", "me/"] {
            assert_eq!(repository(bad), None, "{bad}");
        }
    }

    #[test]
    fn release_answer() {
        let answer = |tag: &str, url: &str| format!(r#"{{"tag_name":"{tag}","body":"Новое","assets":[{{"name":"iskra-browser.zip","browser_download_url":"{url}","digest":"sha256:AB"}}]}}"#);
        let good = "https://github.com/Me/iskra/releases/download/v99.0/iskra-browser.zip";
        let found = parse(&answer("v99.0", good), "me/iskra").unwrap().unwrap();
        assert_eq!((found.version.as_str(), found.sha256.as_deref()), ("99.0", Some("ab")));
        assert_eq!(parse(&answer("v0.1", good), "me/iskra"), Ok(None));
        assert!(parse(&answer("v99.0", "https://evil.com/iskra-browser.zip"), "me/iskra").is_err());
        assert!(parse("<html>", "me/iskra").is_err() && parse(r#"{"message":"Not Found"}"#, "me/iskra").is_err());
    }

    /// Главное, на чём держится обновление: работающую программу можно подменить.
    #[test]
    fn running_program_can_be_replaced() {
        if std::env::var_os("ISKRA_SELF").is_some() {
            let me = std::env::current_exe().unwrap();
            replace(me.parent().unwrap(), &[("self.exe", b"new".to_vec())]).unwrap();
            assert_eq!(std::fs::read(&me).unwrap_or_default().len().min(4), 3);
            return;
        }
        let folder = std::env::temp_dir().join(format!("iskra-self-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::copy(std::env::current_exe().unwrap(), folder.join("self.exe")).unwrap();
        for file in ["WebView2Loader.dll"] {
            let _ = std::fs::copy(file, folder.join(file));
        }
        let done = std::process::Command::new(folder.join("self.exe"))
            .args(["running_program", "--test-threads=1"]).env("ISKRA_SELF", "1").output().unwrap();
        if cfg!(windows) {
            assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stdout));
        }
        assert_eq!(std::fs::read(folder.join("self.exe")).unwrap(), b"new");
        assert!(folder.join("self.exe.0.old").exists());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn install_replaces_or_leaves_everything() {
        let folder = std::env::temp_dir().join(format!("iskra-update-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let read = |name: &str| std::fs::read(folder.join(name)).unwrap();
        std::fs::write(folder.join("iskra.exe"), "старая").unwrap();
        let new = [b"MZ".as_slice(), &[7; 2000]].concat();
        assert!(install_to(&folder, b"junk", "0.9.0").is_err());
        assert!(install_to(&folder, &archive("0.9.1", b"not a program"), "0.9.0").is_err());
        assert!(install_to(&folder, &archive("0.9.0", &new), "0.9.0").unwrap_err().contains("уже стоит"));
        assert!(install_to(&folder, &archive("0.8.0", &new), "0.9.0").unwrap_err().contains("старее"));
        assert_eq!(read("iskra.exe"), "старая".as_bytes());

        assert_eq!(install_to(&folder, &archive("0.9.1", &new), "0.9.0").unwrap(), "0.9.1");
        assert_eq!((read("iskra.exe"), read("iskra.exe.0.old")), (new.clone(), "старая".as_bytes().to_vec()));
        assert!(!folder.join("src").exists() && !folder.join("iskra.exe.new").exists());

        // Второй файл заменить нельзя: первый тоже должен вернуться.
        std::fs::create_dir_all(folder.join("b.new")).unwrap();
        assert!(replace(&folder, &[("iskra.exe", b"half".to_vec()), ("b", b"x".to_vec())]).is_err());
        assert_eq!(read("iskra.exe"), new);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
