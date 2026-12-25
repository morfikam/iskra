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

fn activity(song: &Song) -> Value {
    let mut assets = json!({ "large_text": song.service });
    if song.art.starts_with("https://") && song.art.len() <= 256 {
        assets["large_image"] = json!(song.art);
    }
    let mut time = json!({ "start": song.time.0 * 1000 });
    if song.time.1 > song.time.0 {
        time["end"] = json!(song.time.1 * 1000);
    }
    let mut all = json!({
        "type": 2,
        // В списке друзей видно название трека, а не название программы.
        "status_display_type": 2,
        "details": fit(&song.title),
        "timestamps": time,
        "assets": assets,
    });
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

fn connect(app: &str) -> Option<Box<dyn Pipe>> {
    let mut pipe = open()?;
    write(&mut *pipe, 0, &json!({ "v": 1, "client_id": app }).to_string())?;
    (read(&mut *pipe)?["evt"] == "READY").then_some(pipe)
}

fn show(pipe: &mut dyn Pipe, song: Option<&Song>, count: u64) -> Option<()> {
    let args = json!({ "pid": std::process::id(), "activity": song.map(activity) });
    write(pipe, 1, &json!({ "cmd": "SET_ACTIVITY", "args": args, "nonce": count.to_string() }).to_string())?;
    let answer = read(pipe)?;
    if answer["evt"] == "ERROR" {
        eprintln!("Discord не принял статус: {}", answer["data"]["message"]);
    }
    Some(())
}

/// Запускает поток, который держит статус. Пока музыки нет, он спит.
pub fn start(app: String) -> Sender<Option<Song>> {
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
                    if pipe.is_none() && wanted.is_some() {
                        pipe = connect(&app);
                    }
                    count += 1;
                    let done = match &mut pipe {
                        Some(pipe) => show(&mut **pipe, wanted.as_ref(), count).is_some(),
                        None => wanted.is_none(),
                    };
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
        let all = activity(&song);
        assert_eq!(all["details"].as_str().unwrap().chars().count(), 128);
        assert!(all.get("state").is_none() && all["assets"].get("large_image").is_none() && all["timestamps"].get("end").is_none());
        let all = activity(&Song { title: "X".into(), artist: "Кто".into(), art: "https://a/b.jpg".into(), service: "Spotify", time: (100, 280) });
        assert_eq!(all["details"].as_str().unwrap().chars().count(), 2);
        assert_eq!((all["type"].as_u64(), all["timestamps"]["end"].as_u64(), all["assets"]["large_image"].as_str()), (Some(2), Some(280_000), Some("https://a/b.jpg")));
    }
}
