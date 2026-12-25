//! Профили и приватные окна. У каждого своя папка данных, а значит свои вкладки, входы на сайты,
//! пароли и настройки. Работают они отдельными процессами и друг друга не видят.

use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Profile {
    /// 0 это основной профиль, его данные лежат прямо в общей папке.
    pub id: u32,
    pub name: String,
    pub color: u8,
}

/// Где работает это окно.
pub struct Place {
    /// Общая папка Qenix.
    pub root: PathBuf,
    /// Папка данных этого окна.
    pub dir: PathBuf,
    /// Профиль. У приватного окна тот, из которого его открыли.
    pub id: u32,
    pub private: bool,
}

/// Просьба показать уже открытое окно, не создавая вкладку.
pub const SHOW: &str = "--show";
/// Служебный запуск: стереть папку закрытого приватного окна.
pub const CLEAN: &str = "--clean";

pub fn list(root: &Path) -> Vec<Profile> {
    let mut all: Vec<Profile> =
        std::fs::read(root.join("profiles.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if all.iter().all(|p| p.id != 0) {
        all.insert(0, Profile { id: 0, name: "Личный".into(), color: 0 });
    }
    all
}

fn save(root: &Path, all: &[Profile]) -> bool {
    let (file, tmp) = (root.join("profiles.json"), root.join("profiles.tmp"));
    serde_json::to_vec(all).is_ok_and(|b| std::fs::write(&tmp, b).is_ok()) && std::fs::rename(tmp, file).is_ok()
}

pub fn dir(root: &Path, id: u32) -> PathBuf {
    if id == 0 { root.to_path_buf() } else { root.join("profiles").join(id.to_string()) }
}

fn clean_name(name: &str) -> String {
    name.trim().chars().filter(|c| !c.is_control()).take(24).collect()
}

/// Создаёт профиль. Внешний вид и настройки берёт у текущего, остальное начинается с нуля.
pub fn create(from: &Place, name: &str, settings: &crate::store::Settings) -> Option<Profile> {
    let mut all = list(&from.root);
    let name = clean_name(name);
    if name.is_empty() {
        return None;
    }
    let id = all.iter().map(|p| p.id).max().unwrap_or(0) + 1;
    let color = (0..7).find(|c| all.iter().all(|p| p.color != *c)).unwrap_or(id as u8 % 7);
    let new = dir(&from.root, id);
    std::fs::create_dir_all(&new).ok()?;
    let data = crate::store::Data { settings: settings.clone(), ..Default::default() };
    std::fs::write(new.join("data.json"), serde_json::to_vec(&data).ok()?).ok()?;
    let _ = std::fs::copy(dir(&from.root, from.id).join("wallpaper.jpg"), new.join("wallpaper.jpg"));
    let profile = Profile { id, name, color };
    all.push(profile.clone());
    save(&from.root, &all).then_some(profile)
}

pub fn rename(root: &Path, id: u32, name: &str) -> bool {
    let (mut all, name) = (list(root), clean_name(name));
    match all.iter_mut().find(|p| p.id == id) {
        Some(p) if !name.is_empty() => p.name = name,
        _ => return false,
    }
    save(root, &all)
}

/// Стирает профиль со всеми его данными. Не выйдет, пока открыто его окно: Windows не даёт
/// переименовать папку, файлы которой заняты.
pub fn remove(root: &Path, id: u32) -> bool {
    let mut all = list(root);
    if id == 0 || all.iter().all(|p| p.id != id) {
        return false;
    }
    let (old, trash) = (dir(root, id), root.join("profiles").join(format!("{id}.old")));
    if old.exists() && std::fs::rename(&old, &trash).is_err() {
        return false;
    }
    all.retain(|p| p.id != id);
    let saved = save(root, &all);
    let _ = std::fs::remove_dir_all(trash);
    saved
}

/// Разбирает параметры запуска. Возвращает место и адреса, которые нужно открыть.
pub fn place(root: PathBuf, arguments: impl Iterator<Item = String>) -> (Place, Vec<String>) {
    let (mut id, mut private, mut addresses) = (0, false, vec![]);
    let mut arguments = arguments.peekable();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--profile" => id = arguments.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            "--private" => private = true,
            SHOW => addresses.push(argument),
            other if other.starts_with("--") => {}
            _ => addresses.push(argument),
        }
    }
    if list(&root).iter().all(|p| p.id != id) {
        id = 0;
    }
    let dir = if private {
        let name = format!("{}-{}", std::process::id(), &crate::new_token()[..8]);
        root.join("private").join(name)
    } else {
        dir(&root, id)
    };
    (Place { root, dir, id, private }, addresses)
}

impl Place {
    /// Запускает ещё одно окно Qenix.
    pub fn launch(&self, id: u32, private: bool, more: &[&str]) -> bool {
        let Some(exe) = crate::update::exe() else { return false };
        let mut command = Command::new(exe);
        command.args(["--profile", &id.to_string()]);
        if private {
            command.arg("--private");
        }
        command.args(more).spawn().is_ok()
    }

    /// Папку занятую движком сразу не стереть, поэтому это делает отдельный короткий процесс.
    pub fn leave(&self) {
        if let (true, Some(name), Some(exe)) = (self.private, self.dir.file_name(), crate::update::exe()) {
            let _ = Command::new(exe).arg(CLEAN).arg(name).spawn();
        }
    }
}

fn is_private_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// Ждёт, пока движок отпустит файлы, и стирает папку приватного окна.
pub fn clean(root: &Path, name: &str) {
    if !is_private_name(name) {
        return;
    }
    let dir = root.join("private").join(name);
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(500));
        let _ = std::fs::remove_dir_all(&dir);
        if !dir.exists() {
            return;
        }
    }
}

/// Стирает то, что осталось от приватных окон, если компьютер выключили раньше времени.
pub fn sweep(root: &Path) {
    let folder = root.join("private");
    std::thread::spawn(move || {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let owner = name.split('-').next().and_then(|p| p.parse().ok());
            if is_private_name(&name) && owner.is_some_and(|pid| !crate::native::alive(pid)) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_live_in_their_own_folders() {
        let root = std::env::temp_dir().join(format!("iskra-profiles-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let text = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter();
        let (main, addresses) = place(root.clone(), text(&["a.com", "--junk", "--show"]));
        assert_eq!((main.id, main.private, main.dir == root), (0, false, true));
        assert_eq!(addresses, ["a.com", "--show"]);

        assert!(create(&main, "  ", &Default::default()).is_none());
        let study = create(&main, " Учёба ", &Default::default()).unwrap();
        assert_eq!((study.id, study.name.as_str(), study.color), (1, "Учёба", 1));
        assert!(rename(&root, 1, "Работа") && !rename(&root, 7, "Нет"));
        assert_eq!(list(&root).len(), 2);
        let (other, _) = place(root.clone(), text(&["--profile", "1"]));
        assert!(other.dir.ends_with("profiles/1") && other.dir.join("data.json").exists());
        assert_eq!(place(root.clone(), text(&["--profile", "99"])).0.id, 0);

        let (secret, _) = place(root.clone(), text(&["--profile", "1", "--private"]));
        assert!(secret.private && secret.id == 1 && secret.dir.starts_with(root.join("private")));
        std::fs::create_dir_all(&secret.dir).unwrap();
        clean(&root, "../profiles");
        clean(&root, "");
        assert!(other.dir.exists());
        clean(&root, secret.dir.file_name().unwrap().to_str().unwrap());
        assert!(!secret.dir.exists());

        assert!(!remove(&root, 0) && remove(&root, 1) && !other.dir.exists());
        assert_eq!(list(&root).len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
