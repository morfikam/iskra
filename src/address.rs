//! Превращает текст из адресной строки в URL: либо это адрес, либо поисковый запрос.

use url::Url;

pub const ENGINES: &[(&str, &str, &str)] = &[
    ("google", "Google", "https://www.google.com/search?q="),
    ("duckduckgo", "DuckDuckGo", "https://duckduckgo.com/?q="),
    ("yandex", "Яндекс", "https://yandex.ru/search/?text="),
    ("bing", "Bing", "https://www.bing.com/search?q="),
];

/// Панель ИИ: код, название, начальная страница, адрес с вопросом.
pub const ASSISTANTS: &[(&str, &str, &str, &str)] = &[
    ("google", "Google AI", "https://www.google.com/search?udm=50", "https://www.google.com/search?udm=50&q="),
    ("chatgpt", "ChatGPT", "https://chatgpt.com/", "https://chatgpt.com/?q="),
    // У Gemini и DeepSeek нет адреса с готовым вопросом, открывается просто чат.
    ("gemini", "Gemini", "https://gemini.google.com/app", ""),
    ("deepseek", "DeepSeek", "https://chat.deepseek.com/", ""),
    ("claude", "Claude", "https://claude.ai/new", "https://claude.ai/new?q="),
    ("perplexity", "Perplexity", "https://www.perplexity.ai/", "https://www.perplexity.ai/search?q="),
];

fn encode(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

pub fn ask(question: Option<&str>, assistant: &str) -> String {
    let ai = ASSISTANTS.iter().find(|a| a.0 == assistant).unwrap_or(&ASSISTANTS[0]);
    match question {
        Some(q) if !ai.3.is_empty() => format!("{}{}", ai.3, encode(q)),
        _ => ai.2.into(),
    }
}

/// Текст запроса, если это страница поиска одного из наших поисковиков.
pub fn search_query(address: &str) -> Option<String> {
    // Имя параметра у каждого поисковика своё: `q` или `text`.
    let name = ENGINES.iter().find_map(|e| {
        let (page, name) = e.2.strip_suffix('=')?.rsplit_once('?')?;
        address.strip_prefix(page)?.starts_with('?').then_some(name)
    })?;
    let url = Url::parse(address).ok()?;
    let query = url.query_pairs().find(|(k, _)| k == name)?.1.into_owned();
    (!query.is_empty()).then_some(query)
}

pub fn host(address: &str) -> String {
    Url::parse(address)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
        .unwrap_or_default()
}

pub fn resolve(input: &str, engine: &str) -> Option<String> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }

    // Путь к файлу, который открыли двойным щелчком: C:\папка\страница.html
    if let [drive, b':', b'\\' | b'/', ..] = text.as_bytes() {
        if drive.is_ascii_alphabetic() {
            let mut url = Url::parse("file:///").ok()?;
            url.path_segments_mut().ok()?.clear().extend(text.split(['\\', '/']));
            return Some(url.into());
        }
    }

    // Полный адрес с разрешённой схемой. javascript: и data: сюда не попадают намеренно.
    if let Ok(url) = Url::parse(text) {
        let allowed = matches!(url.scheme(), "http" | "https" | "file");
        if allowed && (text.contains("://")) {
            return Some(url.into());
        }
    }

    if looks_like_host(text) {
        let scheme = if is_local(text) { "http" } else { "https" };
        if let Ok(url) = Url::parse(&format!("{scheme}://{text}")) {
            return Some(url.into());
        }
    }

    let base = ENGINES
        .iter()
        .find(|e| e.0 == engine)
        .unwrap_or(&ENGINES[0])
        .2;
    Some(format!("{base}{}", encode(text)))
}

fn host_part(text: &str) -> &str {
    let end = text.find(['/', '?', '#']).unwrap_or(text.len());
    let authority = &text[..end];
    match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => authority,
    }
}

fn is_local(text: &str) -> bool {
    let host = host_part(text);
    host == "localhost" || host.parse::<std::net::Ipv4Addr>().is_ok()
}

fn looks_like_host(text: &str) -> bool {
    if text.chars().any(char::is_whitespace) || text.contains('@') {
        return false;
    }
    if is_local(text) {
        return true;
    }
    let host = host_part(text);
    let Some((name, tld)) = host.rsplit_once('.') else {
        return false;
    };
    // «3.14» и «файл.» адресами не считаем: зона это минимум две буквы.
    !name.is_empty()
        && !name.starts_with('.')
        && tld.chars().count() >= 2
        && (tld.chars().all(char::is_alphabetic) || tld.starts_with("xn--"))
        && host.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

#[cfg(test)]
mod tests {
    use super::resolve;

    fn go(s: &str) -> String {
        resolve(s, "google").unwrap()
    }

    #[test]
    fn every_engine_reads_its_own_query() {
        for engine in super::ENGINES {
            let url = resolve("кот & пёс?", engine.0).unwrap();
            assert!(url.starts_with(engine.2), "{url}");
            assert_eq!(super::search_query(&url).as_deref(), Some("кот & пёс?"));
        }
        assert_eq!(super::search_query("https://yandex.ru/search/?lr=1&text=a+b").as_deref(), Some("a b"));
        assert_eq!(super::search_query("https://yandex.ru/maps/?text=a"), None);
    }

    #[test]
    fn windows_paths_open_as_files() {
        assert_eq!(resolve(r"C:\Мои\a#1 b.html", "google").as_deref(), Some("file:///C:/%D0%9C%D0%BE%D0%B8/a%231%20b.html"));
        assert!(resolve("c: что это", "google").unwrap().contains("google"));
    }

    #[test]
    fn addresses() {
        assert_eq!(go("youtube.com"), "https://youtube.com/");
        assert_eq!(go(" https://a.b/c?d=1#e "), "https://a.b/c?d=1#e");
        assert_eq!(go("docs.rs/wry"), "https://docs.rs/wry");
        assert_eq!(go("localhost:3000/x"), "http://localhost:3000/x");
        assert_eq!(go("192.168.0.1"), "http://192.168.0.1/");
        assert!(go("пример.укр").starts_with("https://xn--"));
    }

    #[test]
    fn searches() {
        for q in ["погода киев", "rust", "3.14", "что такое a.b c", "me@mail.com", "std::fmt"] {
            assert!(go(q).starts_with("https://www.google.com/search?q="), "{q}");
        }
        assert_eq!(go("c++ & rust"), "https://www.google.com/search?q=c%2B%2B+%26+rust");
        assert!(resolve("x y", "duckduckgo").unwrap().starts_with("https://duckduckgo.com/"));
    }

    #[test]
    fn assistant_gets_the_query() {
        let page = go("рецепт сырников");
        let query = super::search_query(&page).unwrap();
        assert_eq!(query, "рецепт сырников");
        assert!(super::ask(Some(&query), "google").contains("udm=50&q=%D1%80"));
        assert!(super::search_query("https://youtube.com/results?q=x").is_none());
        assert_eq!(super::host("https://www.youtube.com/watch"), "youtube.com");
    }

    #[test]
    fn unsafe_schemes_are_searched() {
        assert!(go("javascript:alert(1)").starts_with("https://www.google.com/"));
        assert!(go("data:text/html,hi").starts_with("https://www.google.com/"));
        assert!(resolve("   ", "google").is_none());
    }
}
