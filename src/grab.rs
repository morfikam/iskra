//! Скачивание картинки или видео со страницы. Качает сам движок, поэтому работают вход на сайт,
//! прокси и VPN. Ответ сайта мы только помечаем как файл: без пометки движок открыл бы его во вкладке.

use serde_json::{json, Value};
use url::Url;

/// Что ответить движку на остановленный запрос.
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub method: &'static str,
    pub parameters: Value,
    /// Это был наш запрос, следить больше не за чем.
    pub done: bool,
    /// Вместо файла пришла страница или ошибка.
    pub refused: bool,
}

/// `wanted` это адреса файла: первый и все, на которые сайт перенаправил.
pub fn answer(event: &Value, wanted: &mut Vec<String>) -> Answer {
    let id = &event["requestId"];
    let pass = |done| Answer { method: "Fetch.continueRequest", parameters: json!({ "requestId": id }), done, refused: false };
    let address = event["request"]["url"].as_str().unwrap_or_default();
    if !wanted.iter().any(|w| w == address) {
        return pass(false);
    }
    let code = event["responseStatusCode"].as_u64().unwrap_or(0);
    let headers = event["responseHeaders"].as_array().cloned().unwrap_or_default();
    let find = |name: &str| {
        headers.iter().find(|h| h["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name))).and_then(|h| h["value"].as_str())
    };
    if (300..400).contains(&code) {
        if let Some(next) = find("location").and_then(|l| Url::parse(address).ok()?.join(l).ok()) {
            wanted.push(next.into());
        }
        return pass(false);
    }
    let page = find("content-type").is_some_and(|t| t.starts_with("text/html"));
    if !(200..300).contains(&code) || page {
        let parameters = json!({ "requestId": id, "errorReason": "Aborted" });
        return Answer { method: "Fetch.failRequest", parameters, done: true, refused: true };
    }
    // Имя файла, если сайт его назвал, сохраняем.
    let kind = match find("content-disposition").and_then(|d| d.split_once(';')) {
        Some((_, rest)) => format!("attachment;{rest}"),
        None => "attachment".into(),
    };
    let mut headers: Vec<Value> = headers
        .iter()
        .filter(|h| !h["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("content-disposition")))
        .cloned()
        .collect();
    headers.push(json!({ "name": "Content-Disposition", "value": kind }));
    let parameters = json!({ "requestId": id, "responseCode": code, "responseHeaders": headers });
    Answer { method: "Fetch.continueResponse", parameters, done: true, refused: false }
}

/// Адрес, который можно скачать: только обычная сеть. Приводим к виду, в котором его назовёт движок.
pub fn address(text: &str) -> Option<String> {
    let mut url = Url::parse(text).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    url.set_fragment(None);
    Some(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_wanted_file_is_marked() {
        let event = |url: &str, code: u64, headers: Value| json!({ "requestId": "7", "request": { "url": url }, "responseStatusCode": code, "responseHeaders": headers });
        let mut wanted = vec![address("https://a.com/pic.jpg#x").unwrap()];
        let foreign = answer(&event("https://b.com/frame", 200, json!([])), &mut wanted);
        assert_eq!((foreign.method, foreign.done), ("Fetch.continueRequest", false));

        let moved = answer(&event("https://a.com/pic.jpg", 302, json!([{ "name": "Location", "value": "/real.jpg" }])), &mut wanted);
        assert_eq!((moved.method, moved.done), ("Fetch.continueRequest", false));
        let file = answer(
            &event("https://a.com/real.jpg", 200, json!([{ "name": "content-disposition", "value": "inline; filename=\"я.jpg\"" }, { "name": "X", "value": "1" }])),
            &mut wanted,
        );
        assert!(file.done && !file.refused);
        assert_eq!(file.parameters["responseHeaders"], json!([{ "name": "X", "value": "1" }, { "name": "Content-Disposition", "value": "attachment; filename=\"я.jpg\"" }]));

        assert!(answer(&event("https://a.com/real.jpg", 403, json!([])), &mut wanted).refused);
        assert!(answer(&event("https://a.com/real.jpg", 200, json!([{ "name": "Content-Type", "value": "text/html" }])), &mut wanted).refused);
        assert_eq!(address("blob:https://a.com/1"), None);
        assert_eq!(address("file:///c:/x"), None);
    }
}
