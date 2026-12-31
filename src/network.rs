//! Прокси, User-Agent и адрес переводчика.

use url::Url;

/// Принимает только `схема://узел:порт`. Строка попадает в параметры запуска движка,
/// поэтому ничего лишнего (пробелов, кавычек, других ключей) в ней быть не должно.
pub fn proxy(text: &str) -> Option<String> {
    let text = text.trim();
    let text = if text.contains("://") { text.to_string() } else { format!("http://{text}") };
    let (scheme, rest) = text.split_once("://")?;
    let (host, port) = rest.trim_end_matches('/').rsplit_once(':')?;
    let good = matches!(scheme, "http" | "https" | "socks5" | "socks4")
        && !host.is_empty()
        && !host.starts_with('-')
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        && port.parse::<u16>().is_ok_and(|p| p > 0);
    good.then(|| format!("{scheme}://{host}:{port}"))
}

pub const AGENTS: &[(&str, &str)] = &[
    ("", "Обычный"),
    ("chrome", "Chrome на Windows"),
    ("firefox", "Firefox на Windows"),
    ("safari", "Safari на Mac"),
    ("android", "Телефон Android"),
    ("iphone", "iPhone"),
];

/// `engine` это версия движка: старая версия Chrome выглядела бы подозрительно.
pub fn user_agent(id: &str, engine: &str) -> Option<String> {
    let major = engine.split('.').next().filter(|v| v.parse::<u32>().is_ok_and(|v| v > 100)).unwrap_or("150");
    let webkit = "AppleWebKit/537.36 (KHTML, like Gecko)";
    Some(match id {
        "chrome" => format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) {webkit} Chrome/{major}.0.0.0 Safari/537.36"),
        "firefox" => "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:150.0) Gecko/20100101 Firefox/150.0".into(),
        "safari" => "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15".into(),
        "android" => format!("Mozilla/5.0 (Linux; Android 10; K) {webkit} Chrome/{major}.0.0.0 Mobile Safari/537.36"),
        "iphone" => "Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1".into(),
        _ => return None,
    })
}

/// Страница Cloudflare, которая отвечает, каким видит посетителя: `ключ=значение` по строкам.
pub const TRACE: &str = "https://www.cloudflare.com/cdn-cgi/trace";

/// Страна (две буквы) и идёт ли связь через WARP. `None`, если это не ответ Cloudflare.
pub fn trace(text: &str) -> Option<(String, bool)> {
    let find = |key: &str| text.lines().find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('='));
    let country = find("loc").filter(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_alphanumeric()))?;
    Some((country.to_ascii_uppercase(), find("warp").is_some_and(|w| w == "on" || w == "plus")))
}

pub fn is_translated(address: &str) -> bool {
    Url::parse(address).ok().and_then(|u| u.host_str().map(|h| h.ends_with(".translate.goog"))).unwrap_or(false)
}

/// Название языка для просьбы к ИИ: «переведи на … язык».
pub fn language(code: &str) -> &'static str {
    match code {
        "uk" => "украинский",
        "en" => "английский",
        "pl" => "польский",
        "de" => "немецкий",
        _ => "русский",
    }
}

/// Код языка из настроек. Чужое значение в скрипт не попадёт.
pub fn language_code(code: &str) -> &str {
    if matches!(code, "uk" | "ru" | "en" | "pl" | "de") { code } else { "ru" }
}

pub fn translate(address: &str, language: &str) -> Option<String> {
    let url = Url::parse(address).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    let language = language_code(language);
    let target: String = url::form_urlencoded::byte_serialize(url.as_str().as_bytes()).collect();
    Some(format!("https://translate.google.com/translate?sl=auto&tl={language}&u={target}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_cannot_inject_flags() {
        assert_eq!(proxy("127.0.0.1:8080").as_deref(), Some("http://127.0.0.1:8080"));
        assert_eq!(proxy(" socks5://my-host.net:1080/ ").as_deref(), Some("socks5://my-host.net:1080"));
        for bad in ["", "host", "host:0", "host:99999", "ftp://a:1", "a:1 --no-sandbox", "a\" --x:1", "http://user:pw@a:1", "-x:1"] {
            assert_eq!(proxy(bad), None, "{bad}");
        }
    }

    #[test]
    fn trace_is_read_strictly() {
        assert_eq!(trace("fl=1\nip=1.2.3.4\nloc=UA\nwarp=on\n"), Some(("UA".into(), true)));
        assert_eq!(trace("loc=PL\nwarp=off"), Some(("PL".into(), false)));
        assert_eq!(trace("<html>loc</html>"), None);
        assert_eq!(trace("loc=<b>"), None);
    }

    #[test]
    fn agents_and_translation() {
        assert!(user_agent("chrome", "158.0.1.2").unwrap().contains("Chrome/158.0.0.0"));
        assert_eq!(user_agent("", "158.0"), None);
        let url = translate("https://a.com/?x=1&y=2", "uk").unwrap();
        assert!(url.ends_with("tl=uk&u=https%3A%2F%2Fa.com%2F%3Fx%3D1%26y%3D2"));
        assert!(is_translated("https://a-com.translate.goog/?x"));
        assert!(!is_translated("https://translate.goog.evil.com/"));
        assert_eq!(translate("file:///c:/x", "uk"), None);
    }
}
