//! Перенесённые пароли. Файл шифрует Windows ключом учётной записи: на другом компьютере
//! или под другим пользователем он не откроется. Интерфейс получает только сайты и логины.

use crate::{address, native};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Clone)]
struct Login {
    url: String,
    user: String,
    password: String,
}

/// То, что можно показывать.
#[derive(Serialize, Clone)]
pub struct Entry {
    pub id: usize,
    pub site: String,
    pub user: String,
    #[serde(skip)]
    secure: bool,
}

pub struct Vault {
    file: PathBuf,
    pub entries: Vec<Entry>,
}

impl Vault {
    pub fn open(dir: &Path) -> Self {
        let mut vault = Self { file: dir.join("passwords.bin"), entries: vec![] };
        vault.entries = describe(&vault.read().unwrap_or_default());
        vault
    }

    /// Пароли расшифровываются только на время действия и не остаются в памяти программы.
    fn read(&self) -> Option<Vec<Login>> {
        let bytes = fs::read(&self.file).ok()?;
        serde_json::from_slice(&native::unprotect(&bytes)?).ok()
    }

    fn write(&mut self, logins: &[Login]) -> bool {
        let saved = serde_json::to_vec(logins).ok().and_then(|b| native::protect(&b)).is_some_and(|bytes| {
            let tmp = self.file.with_extension("tmp");
            fs::write(&tmp, bytes).and_then(|_| fs::rename(&tmp, &self.file)).is_ok()
        });
        if saved {
            self.entries = describe(logins);
        }
        saved
    }

    /// Возвращает (добавлено, обновлено) или `None`, если это не файл с паролями.
    pub fn import(&mut self, csv: &str) -> Option<(usize, usize)> {
        let found = from_csv(csv)?;
        // Повреждённый или чужой файл не затираем молча.
        let mut logins = if self.file.exists() { self.read()? } else { vec![] };
        let (mut added, mut updated) = (0, 0);
        for login in found {
            let same = |l: &&mut Login| address::host(&l.url) == address::host(&login.url) && l.user == login.user;
            match logins.iter_mut().find(same) {
                Some(old) if old.password != login.password => {
                    *old = login;
                    updated += 1;
                }
                Some(_) => {}
                None => {
                    logins.push(login);
                    added += 1;
                }
            }
        }
        self.write(&logins).then_some((added, updated))
    }

    pub fn remove(&mut self, id: usize) {
        if let Some(mut logins) = self.read().filter(|l| id < l.len()) {
            logins.remove(id);
            self.write(&logins);
        }
    }

    pub fn clear(&mut self) {
        if fs::remove_file(&self.file).is_ok() {
            self.entries.clear();
        }
    }

    /// Номера логинов, которые можно предложить на открытой странице.
    pub fn matching(&self, page: &str) -> Vec<usize> {
        self.entries.iter().filter(|e| near(page, &e.site, e.secure)).map(|e| e.id).collect()
    }

    /// Какой логин подставить самим. Если человек уже начал вводить имя, подходит только оно.
    pub fn best(&self, page: &str, typed: &str) -> Option<usize> {
        let host = address::host(page);
        let mut ids = self.matching(page);
        ids.retain(|id| fits(page, &self.entries[*id].site, self.entries[*id].secure));
        ids.retain(|id| typed.is_empty() || self.entries[*id].user.eq_ignore_ascii_case(typed));
        // Пароль именно от этого адреса важнее пароля от всего сайта, а из равных первый, последний выбранный.
        ids.iter().find(|id| self.entries[**id].site == host).or(ids.first()).copied()
    }

    /// Выбранный логин становится первым: в следующий раз подставится он.
    pub fn prefer(&mut self, id: usize) {
        if let Some(mut logins) = self.read().filter(|l| id > 0 && id < l.len()) {
            let login = logins.remove(id);
            logins.insert(0, login);
            self.write(&logins);
        }
    }

    /// Логин и пароль, только если они от сайта этой страницы.
    pub fn secret(&self, id: usize, page: &str) -> Option<(String, String)> {
        self.entries.get(id).filter(|e| near(page, &e.site, e.secure))?;
        let login = self.read()?.into_iter().nth(id)?;
        Some((login.user, login.password))
    }
}

fn describe(logins: &[Login]) -> Vec<Entry> {
    let entry = |(id, l): (usize, &Login)| Entry {
        id,
        site: address::host(&l.url),
        user: l.user.clone(),
        secure: !l.url.starts_with("http://"),
    };
    logins.iter().enumerate().map(entry).collect()
}

/// Подходит тот же сайт или его поддомен. Пароль от https-сайта не отдаём странице без шифрования.
fn fits(page: &str, site: &str, secure: bool) -> bool {
    let host = address::host(page);
    let same = !site.is_empty() && (host == site || host.strip_suffix(site).is_some_and(|rest| rest.ends_with('.')));
    same && (page.starts_with("https://") || (!secure && page.starts_with("http://")))
}

/// То же, но с соседними поддоменами одного сайта: `id.site.com` и `www.site.com`.
/// Сама Искра туда ничего не подставляет, только по нажатию.
fn near(page: &str, site: &str, secure: bool) -> bool {
    let owner = |host: &str| psl::domain_str(host).map(str::to_lowercase);
    let encrypted = page.starts_with("https://") || (!secure && page.starts_with("http://"));
    fits(page, site, secure) || (encrypted && owner(&address::host(page)).is_some_and(|o| owner(site) == Some(o)))
}

/// Понимает файлы Chrome, Edge, Brave, Opera, Vivaldi, Яндекса, Firefox и Safari:
/// порядок колонок у них разный, поэтому смотрим на заголовки.
fn from_csv(text: &str) -> Option<Vec<Login>> {
    let mut rows = rows(text.trim_start_matches('\u{feff}')).into_iter();
    let header: Vec<String> = rows.next()?.iter().map(|c| c.trim().to_lowercase()).collect();
    let column = |names: &[&str]| header.iter().position(|h| names.contains(&h.as_str()));
    let url = column(&["url", "website", "login_uri", "origin"])?;
    let user = column(&["username", "login", "user", "login_username"])?;
    let password = column(&["password", "login_password"])?;
    let mut logins = vec![];
    for row in rows {
        let cell = |i: usize| row.get(i).cloned().unwrap_or_default();
        let login = Login { url: cell(url), user: cell(user), password: cell(password) };
        if login.url.starts_with("http") && !login.password.is_empty() && !address::host(&login.url).is_empty() {
            logins.push(login);
        }
    }
    Some(logins)
}

/// CSV с кавычками: внутри них могут быть запятые, переносы строк и удвоенные кавычки.
fn rows(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell, mut quoted) = (vec![], vec![], String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if cell.is_empty() => quoted = true,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\n' | '\r' if !quoted => {
                if !cell.is_empty() || !row.is_empty() {
                    row.push(std::mem::take(&mut cell));
                    rows.push(std::mem::take(&mut row));
                }
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHROME: &str = "name,url,username,password,note\r\nx,https://www.site.com/login,me,\"a,\"\"b\"\"\",\r\ny,https://b.org/,you,p2,\"две\nстроки\"\r\nz,android://x,u,p,\r\n";
    const FIREFOX: &str = "\"url\",\"username\",\"password\",\"httpRealm\"\n\"https://b.org\",\"you\",\"new\",\"\"\n\"http://local.net\",\"u\",\"p\",\"\"\n";

    #[test]
    fn picks_the_right_login() {
        let dir = std::env::temp_dir().join(format!("iskra-best-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut vault = Vault::open(&dir);
        vault.import("url,username,password\nhttps://site.com/,one,1\nhttps://id.site.com/,two,2\nhttps://site.com/,Three,3\nhttps://a.github.io/,x,4\n").unwrap();
        let user = |v: &Vault, id: Option<usize>| id.map(|i| v.entries[i].user.clone());
        assert_eq!(user(&vault, vault.best("https://site.com/login", "")).as_deref(), Some("one"));
        assert_eq!(user(&vault, vault.best("https://id.site.com/", "")).as_deref(), Some("two"));
        assert_eq!(user(&vault, vault.best("https://site.com/", "three")).as_deref(), Some("Three"));
        assert_eq!(vault.best("https://site.com/", "другой"), None);
        assert_eq!(vault.best("http://site.com/", ""), None);
        // Соседний поддомен: предложить можно, подставить самим нельзя.
        assert_eq!((vault.matching("https://two.site.com/").len(), vault.best("https://x.id.site.com.evil.com/", "")), (3, None));
        assert_eq!(vault.matching("https://b.github.io/").len(), 0);
        let only_id = vault.entries.iter().find(|e| e.user == "x").unwrap().id;
        assert!(vault.secret(only_id, "https://b.github.io/").is_none());
        let three = vault.best("https://site.com/", "three").unwrap();
        vault.prefer(three);
        assert_eq!(user(&vault, vault.best("https://site.com/", "")).as_deref(), Some("Three"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_and_matches() {
        let dir = std::env::temp_dir().join(format!("iskra-vault-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut vault = Vault::open(&dir);
        assert_eq!(vault.import(CHROME), Some((2, 0)));
        assert_eq!(vault.import(FIREFOX), Some((1, 1)));
        assert_eq!(vault.import("просто,текст\n1,2"), None);
        let vault = Vault::open(&dir);
        assert_eq!(vault.entries.len(), 3);
        let id = vault.matching("https://www.site.com/x")[0];
        assert_eq!(vault.secret(id, "https://site.com/"), Some(("me".into(), "a,\"b\"".into())));
        assert_eq!(vault.matching("https://login.site.com/").len(), 1);
        // Похожие адреса, чужие сайты и страницы без шифрования пароля не получат.
        for page in ["https://evilsite.com/", "https://site.com.evil.org/", "http://site.com/", "https://b.org.x/", "file:///site.com"] {
            assert!(vault.matching(page).is_empty(), "{page}");
            assert_eq!(vault.secret(id, page), None, "{page}");
        }
        assert_eq!(vault.matching("http://local.net/").len(), 1);
        // Пароли не должны лежать в файле открытым текстом.
        #[cfg(windows)]
        assert!(!String::from_utf8_lossy(&fs::read(dir.join("passwords.bin")).unwrap()).contains("site.com"));
        fs::remove_dir_all(dir).unwrap();
    }
}
