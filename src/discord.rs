//! Статус «Слушает» в Discord. Программа Discord на этом же компьютере принимает его через
//! локальный канал, в интернет Искра для этого не ходит. Входить в аккаунт не нужно.

use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    sync::mpsc::{channel, RecvTimeoutError, Sender},
    time::{Duration, Instant},
};

/// Номер приложения «Искра» в Discord: по нему берётся название в статусе. Это не секрет.
const APP: &str = "1586068831116198045";
/// Discord принимает не больше пяти обновлений за 20 секунд.
const PAUSE: Duration = Duration::from_secs(4);
/// Между треками бывает короткая тишина, из-за неё статус не убираем.
const QUIET: Duration = Duration::from_secs(4);
const RETRY: Duration = Duration::from_secs(20);

pub fn app() -> String {
    #[cfg(debug_assertions)]
    if let Ok(id) = std::env::var("ISKRA_DISCORD") {
        return id;
    }
    APP.into()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub art: String,
    pub service: &'static str,
    /// Начало и конец трека, секунды Unix. Конец 0, если длина неизвестна.
    pub time: (u64, u64),
}

/// Что происходит со статусом: для строки в настройках.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Программа Discord не найдена.
    Absent,
    Shown,
    Hidden,
    Refused(String),
}

/// Музыкальный ли это сайт и как он называется. Видео и остальные сайты в статус не попадают.
pub fn service(host: &str) -> Option<&'static str> {
    let is = |site: &str| host == site || host.strip_suffix(site).is_some_and(|rest| rest.ends_with('.'));
    Some(match host {
        "music.youtube.com" => "YouTube Music",
        "music.apple.com" => "Apple Music",
        _ if host.starts_with("music.yandex.") => "Яндекс Музыка",
        _ if is("spotify.com") => "Spotify",
        _ if is("soundcloud.com") => "SoundCloud",
        _ if is("vk.com") || is("vk.ru") => "VK Музыка",
        _ if is("deezer.com") => "Deezer",
        _ if is("zvuk.com") => "Звук",
        _ => return None,
    })
}

/// Discord требует от 2 до 128 знаков.
fn fit(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut text: String = text.chars().take(128).collect();
    while text.chars().count() < 2 {
        text.push('\u{200b}');
    }
    Some(text)
}

/// `plain`: без новых полей, их понимает не каждый Discord.
fn activity(song: &Song, plain: bool) -> Value {
    let mut assets = json!({ "large_text": song.service });
    if !plain && song.art.starts_with("https://") && song.art.len() <= 256 {
        assets["large_image"] = json!(song.art);
    }
    let mut all = json!({
        "type": 2,
        "details": fit(&song.title),
        "assets": assets,
    });
    if !plain {
        // В списке друзей видно название трека, а не название программы.
        all["status_display_type"] = json!(2);
    }
    // Пока сайт не сказал, где сейчас трек, времени в статусе нет.
    if song.time.0 > 0 {
        all["timestamps"] = json!({ "start": song.time.0 * 1000 });
        if song.time.1 > song.time.0 {
            all["timestamps"]["end"] = json!(song.time.1 * 1000);
        }
    }
    if let Some(artist) = fit(&song.artist) {
        all["state"] = json!(artist);
    }
    all
}

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}

fn open() -> Option<Box<dyn Pipe>> {
    (0..10).find_map(|n| {
        #[cfg(windows)]
        let pipe = std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{n}")).ok()?;
        #[cfg(not(windows))]
        let pipe = {
            let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or("/tmp".into());
            std::os::unix::net::UnixStream::connect(format!("{dir}/discord-ipc-{n}")).ok()?
        };
        Some(Box::new(pipe) as Box<dyn Pipe>)
    })
}

fn write(pipe: &mut dyn Pipe, code: u32, text: &str) -> Option<()> {
    let mut frame = code.to_le_bytes().to_vec();
    frame.extend((text.len() as u32).to_le_bytes());
    frame.extend(text.as_bytes());
    pipe.write_all(&frame).ok()
}

/// Ждёт ответ. `None`: Discord закрыл связь.
fn read(pipe: &mut dyn Pipe) -> Option<Value> {
    loop {
        let mut head = [0; 8];
        pipe.read_exact(&mut head).ok()?;
        let number = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().unwrap());
        let mut body = vec![0; number(4).min(1 << 20) as usize];
        pipe.read_exact(&mut body).ok()?;
        match number(0) {
            1 => return serde_json::from_slice(&body).ok(),
            3 => write(pipe, 4, &String::from_utf8_lossy(&body))?,
            _ => return None,
        }
    }
}

/// Ошибка с текстом: Discord ответил отказом. Без текста: до него не достучались.
fn connect(app: &str) -> Result<Box<dyn Pipe>, Option<String>> {
    let mut pipe = open().ok_or(None)?;
    write(&mut *pipe, 0, &json!({ "v": 1, "client_id": app }).to_string()).ok_or(None)?;
    let answer = read(&mut *pipe).ok_or(Some("связь закрыта сразу после приветствия".to_string()))?;
    if answer["evt"] == "READY" { Ok(pipe) } else { Err(Some(answer["data"]["message"].as_str().unwrap_or("неизвестная ошибка").into())) }
}

/// `None`: связь пропала.
fn show(pipe: &mut dyn Pipe, song: Option<&Song>, count: u64) -> Option<State> {
    let mut problem = String::new();
    for plain in [false, true] {
        let args = json!({ "pid": std::process::id(), "activity": song.map(|s| activity(s, plain)) });
        write(pipe, 1, &json!({ "cmd": "SET_ACTIVITY", "args": args, "nonce": format!("{count}-{plain}") }).to_string())?;
        let answer = read(pipe)?;
        if answer["evt"] != "ERROR" {
            return Some(if song.is_some() { State::Shown } else { State::Hidden });
        }
        problem = answer["data"]["message"].as_str().unwrap_or_default().chars().take(200).collect();
    }
    Some(State::Refused(problem))
}

/// Запускает поток, который держит статус. Пока музыки нет, он спит.
pub fn start(app: String, report: impl Fn(State) + Send + 'static) -> Sender<Option<Song>> {
    let (sender, songs) = channel::<Option<Song>>();
    std::thread::spawn(move || {
        let (mut wanted, mut shown): (Option<Song>, Option<Song>) = (None, None);
        let mut pipe: Option<Box<dyn Pipe>> = None;
        let (mut next, mut free, mut count) = (Instant::now(), Instant::now(), 0);
        loop {
            let message = if wanted == shown {
                songs.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                songs.recv_timeout(next.saturating_duration_since(Instant::now()))
            };
            match message {
                Ok(song) => {
                    if song.is_none() && wanted.is_some() {
                        next = free.max(Instant::now() + QUIET);
                    } else if song.is_some() {
                        next = free;
                    }
                    wanted = song;
                }
                // Искра закрылась. Связь рвётся, и Discord убирает статус сам.
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    let mut state = None;
                    if pipe.is_none() && wanted.is_some() {
                        match connect(&app) {
                            Ok(open) => pipe = Some(open),
                            Err(None) => state = Some(State::Absent),
                            Err(Some(text)) => state = Some(State::Refused(text)),
                        }
                    }
                    count += 1;
                    let done = match &mut pipe {
                        Some(open) => {
                            state = show(&mut **open, wanted.as_ref(), count);
                            state.is_some()
                        }
                        None => wanted.is_none(),
                    };
                    report(state.unwrap_or(if wanted.is_none() { State::Hidden } else { State::Absent }));
                    if done {
                        shown = wanted.clone();
                        free = Instant::now() + PAUSE;
                    } else {
                        // Discord закрыт или перезапускается.
                        (pipe, shown) = (None, None);
                        free = Instant::now() + RETRY;
                        next = free;
                    }
                }
            }
        }
    });
    sender
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_music_sites() {
        assert_eq!(service("music.yandex.ru"), Some("Яндекс Музыка"));
        assert_eq!(service("m.soundcloud.com"), Some("SoundCloud"));
        for other in ["youtube.com", "yandex.ru", "notspotify.com", "vk.com.evil.net", ""] {
            assert_eq!(service(other), None, "{other}");
        }
    }

    #[test]
    fn activity_fits_discord_limits() {
        let song = Song { title: "я".repeat(300), artist: " ".into(), art: "http://a/b".into(), service: "Spotify", time: (100, 0) };
        let all = activity(&song, false);
        assert_eq!(all["details"].as_str().unwrap().chars().count(), 128);
        assert!(activity(&song, true).get("status_display_type").is_none());
        assert!(all.get("state").is_none() && all["assets"].get("large_image").is_none() && all["timestamps"].get("end").is_none());
        let all = activity(&Song { title: "X".into(), artist: "Кто".into(), art: "https://a/b.jpg".into(), service: "Spotify", time: (100, 280) }, false);
        assert_eq!(all["details"].as_str().unwrap().chars().count(), 2);
        assert_eq!((all["type"].as_u64(), all["timestamps"]["end"].as_u64(), all["assets"]["large_image"].as_str()), (Some(2), Some(280_000), Some("https://a/b.jpg")));
    }

    /// Настоящий разговор с программой на другом конце канала. Запускается вручную.
    #[test]
    #[ignore]
    fn talk() {
        let (sender, states) = channel();
        let line = start("123".into(), move |s| drop(sender.send(s)));
        line.send(Some(Song { title: "Трек".into(), artist: "Кто".into(), art: String::new(), service: "SoundCloud", time: (100, 280) })).unwrap();
        println!("{:?}", states.recv_timeout(Duration::from_secs(15)));
    }
}
