//! Сравнивает Qenix с установленными браузерами в одинаковых условиях.
//!
//! Каждый браузер запускается с новым временным профилем внутри Job Object: так считаются
//! все его дочерние процессы, а закрываются только те, что запустила эта программа.
//! Открытые у пользователя браузеры и их данные не затрагиваются.

#[cfg_attr(not(windows), allow(unused))]
#[path = "../metrics.rs"]
mod metrics;

#[cfg(not(windows))]
fn main() {
    eprintln!("Сравнение работает только в Windows");
}

#[cfg(windows)]
fn main() {
    if let Err(error) = bench::run() {
        eprintln!("Ошибка: {error}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod bench {
    use super::metrics;
    use std::{
        fmt::Write as _,
        path::{Path, PathBuf},
        thread::sleep,
        time::{Duration, Instant},
    };
    use windows::{
        core::{BOOL, HSTRING, PWSTR},
        Win32::{
            Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT},
            System::{
                JobObjects::*,
                Threading::{
                    CreateProcessW, ResumeThread, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
                    PROCESS_INFORMATION, STARTUPINFOW,
                },
            },
            UI::WindowsAndMessaging::{EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible},
        },
    };

    type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

    /// Обычные сайты без входа в аккаунт.
    const SITES: &[&str] = &[
        "https://en.wikipedia.org/wiki/Rust_(programming_language)",
        "https://github.com/rust-lang/rust",
        "https://www.youtube.com/",
        "https://www.bbc.com/news",
        "https://stackoverflow.com/questions",
        "https://www.reddit.com/r/rust/",
        "https://doc.rust-lang.org/book/",
        "https://www.imdb.com/",
        "https://developer.mozilla.org/en-US/docs/Web",
        "https://uk.wikipedia.org/wiki/Київ",
    ];

    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Iskra(&'static str),
        Chromium,
        Firefox,
    }

    struct Browser {
        name: String,
        exe: PathBuf,
        kind: Kind,
    }

    struct Job(HANDLE);

    impl Job {
        fn new() -> Result<Self> {
            unsafe {
                let job = CreateJobObjectW(None, None)?;
                let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &limits as *const _ as _,
                    std::mem::size_of_val(&limits) as u32,
                )?;
                Ok(Self(job))
            }
        }

        fn start(&self, exe: &Path, arguments: &[String], environment: &[(&str, String)]) -> Result<()> {
            let mut line = format!("\"{}\"", exe.display());
            for argument in arguments {
                write!(line, " \"{argument}\"")?;
            }
            let mut line: Vec<u16> = line.encode_utf16().chain([0]).collect();
            let mut block: Vec<u16> = vec![];
            for (key, value) in std::env::vars() {
                if !key.starts_with('=') && !environment.iter().any(|e| e.0.eq_ignore_ascii_case(&key)) {
                    block.extend(format!("{key}={value}").encode_utf16().chain([0]));
                }
            }
            for (key, value) in environment {
                block.extend(format!("{key}={value}").encode_utf16().chain([0]));
            }
            block.push(0);
            let startup = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
            let mut process = PROCESS_INFORMATION::default();
            unsafe {
                CreateProcessW(
                    &HSTRING::from(exe.as_os_str()),
                    Some(PWSTR(line.as_mut_ptr())),
                    None,
                    None,
                    false,
                    // Запускаем на паузе, чтобы ни один дочерний процесс не ускользнул от учёта.
                    CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
                    Some(block.as_ptr() as _),
                    None,
                    &startup,
                    &mut process,
                )?;
                let assigned = AssignProcessToJobObject(self.0, process.hProcess);
                ResumeThread(process.hThread);
                let _ = CloseHandle(process.hThread);
                let _ = CloseHandle(process.hProcess);
                assigned?;
            }
            Ok(())
        }

        fn pids(&self) -> Vec<u32> {
            // Заголовок из двух u32, дальше массив usize.
            let mut buffer = vec![0usize; 1 + 2048];
            unsafe {
                let ok = QueryInformationJobObject(
                    Some(self.0),
                    JobObjectBasicProcessIdList,
                    buffer.as_mut_ptr() as _,
                    (buffer.len() * std::mem::size_of::<usize>()) as u32,
                    None,
                );
                if ok.is_err() {
                    return vec![];
                }
                let count = *(buffer.as_ptr() as *const u32).add(1) as usize;
                buffer[1..=count.min(2048)].iter().map(|p| *p as u32).collect()
            }
        }

        fn stop(self) {
            unsafe {
                let _ = TerminateJobObject(self.0, 0);
                for _ in 0..50 {
                    if self.pids().is_empty() {
                        break;
                    }
                    sleep(Duration::from_millis(100));
                }
                let _ = CloseHandle(self.0);
            }
            sleep(Duration::from_millis(700));
        }
    }

    /// Ждёт первое видимое окно браузера.
    fn wait_window(job: &Job, limit: Duration) -> Option<Duration> {
        struct Search {
            pids: Vec<u32>,
            found: bool,
        }
        unsafe extern "system" fn each(window: HWND, data: LPARAM) -> BOOL {
            let search = &mut *(data.0 as *mut Search);
            let mut pid = 0;
            let mut rect = RECT::default();
            GetWindowThreadProcessId(window, Some(&mut pid));
            let big = GetWindowRect(window, &mut rect).is_ok()
                && rect.right - rect.left > 250
                && rect.bottom - rect.top > 150;
            search.found |= big && IsWindowVisible(window).as_bool() && search.pids.contains(&pid);
            BOOL::from(!search.found)
        }
        let start = Instant::now();
        while start.elapsed() < limit {
            let mut search = Search { pids: job.pids(), found: false };
            let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut search as *mut _ as isize)) };
            if search.found {
                return Some(start.elapsed());
            }
            sleep(Duration::from_millis(10));
        }
        None
    }

    #[derive(Default)]
    struct Outcome {
        first: Option<Duration>,
        again: Option<Duration>,
        memory: u64,
        cpu: f64,
        gpu: Option<f64>,
        processes: usize,
    }

    fn command(browser: &Browser, profile: &Path, urls: &[String]) -> (Vec<String>, Vec<(&'static str, String)>) {
        let folder = profile.display().to_string();
        let mut arguments = vec![];
        let mut environment = vec![];
        match browser.kind {
            Kind::Iskra(mode) => {
                let _ = std::fs::write(
                    profile.join("data.json"),
                    format!(r#"{{"settings":{{"mode":"{mode}","autoGame":false}}}}"#),
                );
                environment.push(("ISKRA_DATA", folder));
                // Остальные браузеры грузят все вкладки сразу, Qenix должна делать то же самое.
                environment.push(("ISKRA_LOAD_ALL", "1".into()));
            }
            Kind::Chromium => {
                arguments.push(format!("--user-data-dir={folder}"));
                arguments.extend(["--no-first-run".into(), "--no-default-browser-check".into()]);
            }
            Kind::Firefox => {
                let _ = std::fs::write(
                    profile.join("user.js"),
                    "user_pref(\"browser.aboutwelcome.enabled\", false);\n\
                     user_pref(\"datareporting.policy.dataSubmissionEnabled\", false);\n",
                );
                arguments.extend(["-no-remote".into(), "-profile".into(), folder]);
            }
        }
        if urls.is_empty() && browser.kind == Kind::Chromium {
            arguments.push("about:blank".into());
        }
        arguments.extend(urls.iter().cloned());
        (arguments, environment)
    }

    fn measure(browser: &Browser, urls: &[String], settle: Duration) -> Result<Outcome> {
        let profile = std::env::temp_dir().join(format!("iskra-bench-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&profile);
        std::fs::create_dir_all(&profile)?;
        let mut outcome = Outcome::default();
        let (arguments, environment) = command(browser, &profile, urls);

        // Первый запуск создаёт профиль, второй идёт уже по готовому.
        if urls.is_empty() {
            let job = Job::new()?;
            job.start(&browser.exe, &arguments, &environment)?;
            outcome.first = wait_window(&job, Duration::from_secs(30));
            sleep(Duration::from_secs(5));
            job.stop();
        }
        let job = Job::new()?;
        job.start(&browser.exe, &arguments, &environment)?;
        outcome.again = wait_window(&job, Duration::from_secs(30));
        sleep(settle);

        let mut gpu = metrics::Gpu::new();
        let snapshot = |job: &Job| -> Vec<(u32, metrics::Usage)> {
            job.pids().into_iter().filter_map(|p| Some((p, metrics::usage(p)?))).collect()
        };
        let (before, start) = (snapshot(&job), Instant::now());
        let (mut memory, mut load, rounds) = (0, 0.0, 10);
        for _ in 0..rounds {
            sleep(Duration::from_secs(1));
            memory += snapshot(&job).iter().map(|p| p.1.memory).sum::<u64>();
            if let Some(gpu) = &mut gpu {
                let all = gpu.read();
                load += job.pids().iter().filter_map(|p| all.get(p)).sum::<f64>();
            }
        }
        let (after, elapsed) = (snapshot(&job), start.elapsed().as_micros() as f64);
        let spent: u64 = after
            .iter()
            .map(|(pid, now)| {
                let old = before.iter().find(|b| b.0 == *pid).map_or(0, |b| b.1.cpu);
                now.cpu.saturating_sub(old)
            })
            .sum();
        outcome.memory = memory / rounds;
        outcome.cpu = spent as f64 / elapsed / metrics::cores() * 100.0;
        outcome.gpu = gpu.map(|_| load / rounds as f64);
        outcome.processes = after.len();
        job.stop();
        let _ = std::fs::remove_dir_all(&profile);
        Ok(outcome)
    }

    fn installed() -> Vec<Browser> {
        let mut list = vec![];
        let own = std::env::current_exe().unwrap_or_default().with_file_name("iskra.exe");
        if own.exists() {
            for (name, mode) in [("Qenix, баланс", "balanced"), ("Qenix, память", "memory")] {
                list.push(Browser { name: name.into(), exe: own.clone(), kind: Kind::Iskra(mode) });
            }
        }
        let known = [
            ("Chrome", "Google\\Chrome\\Application\\chrome.exe", Kind::Chromium),
            ("Edge", "Microsoft\\Edge\\Application\\msedge.exe", Kind::Chromium),
            ("Opera", "Programs\\Opera\\opera.exe", Kind::Chromium),
            ("Opera", "Opera\\opera.exe", Kind::Chromium),
            ("Opera GX", "Programs\\Opera GX\\opera.exe", Kind::Chromium),
            ("Firefox", "Mozilla Firefox\\firefox.exe", Kind::Firefox),
        ];
        for (name, path, kind) in known {
            let exe = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
                .iter()
                .filter_map(std::env::var_os)
                .map(|root| PathBuf::from(root).join(path))
                .find(|p| p.exists());
            if let Some(exe) = exe.filter(|_| !list.iter().any(|b: &Browser| b.name == name)) {
                list.push(Browser { name: name.into(), exe, kind });
            }
        }
        list
    }

    pub fn run() -> Result<()> {
        let mut counts: Vec<usize> = vec![];
        let mut browsers = installed();
        let mut settle = None;
        let mut arguments = std::env::args().skip(1);
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--exe" => {
                    let exe = PathBuf::from(arguments.next().ok_or("после --exe нужен путь к браузеру")?);
                    let name = exe.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    browsers.push(Browser { name, exe, kind: Kind::Chromium });
                }
                "--wait" => settle = Some(arguments.next().ok_or("после --wait нужны секунды")?.parse()?),
                number => counts.push(
                    number.parse().map_err(|_| format!("не понимаю «{number}». Пример: iskra-bench 0 10 20"))?,
                ),
            }
        }
        if counts.is_empty() {
            counts = vec![0, 10];
        }
        if browsers.is_empty() {
            return Err("браузеры не найдены. Положи iskra-bench.exe рядом с iskra.exe".into());
        }

        let names: Vec<&str> = browsers.iter().map(|b| b.name.as_str()).collect();
        println!("Сравниваю: {}", names.join(", "));
        println!("Окна будут открываться и закрываться сами. Не трогай компьютер до конца.\n");
        let busy = metrics::memory_load();
        let mut report = format!("Сравнение браузеров. Занято памяти перед началом: {busy}%\n");
        for count in counts {
            let title = if count == 0 { "Пустая вкладка".into() } else { format!("Вкладок с сайтами: {count}") };
            let urls: Vec<String> = (0..count).map(|i| SITES[i % SITES.len()].to_string()).collect();
            let wait = Duration::from_secs(settle.unwrap_or(if count == 0 { 15 } else { 30 + count as u64 }));
            let mut table = format!(
                "\n{title}\n{:<18}{:>12}{:>12}{:>12}{:>9}{:>9}{:>12}\n",
                "Браузер", "1-й запуск", "2-й запуск", "Память", "ЦП", "GPU", "Процессов"
            );
            for browser in &browsers {
                println!("{title}: {}...", browser.name);
                let time = |t: Option<Duration>| t.map_or("-".into(), |t| format!("{} мс", t.as_millis()));
                match measure(browser, &urls, wait) {
                    Ok(o) => writeln!(
                        table,
                        "{:<18}{:>12}{:>12}{:>12}{:>9}{:>9}{:>12}",
                        browser.name,
                        time(o.first),
                        time(o.again),
                        format!("{} МБ", o.memory >> 20),
                        format!("{:.1}%", o.cpu),
                        o.gpu.map_or("-".into(), |g| format!("{g:.1}%")),
                        o.processes
                    )?,
                    Err(error) => writeln!(table, "{:<18} ошибка: {error}", browser.name)?,
                }
            }
            println!("{table}");
            report.push_str(&table);
        }
        report.push_str(
            "\nЗапуск: время до появления окна. Память: частный рабочий набор всех процессов, среднее за 10 с.\n",
        );
        let file = std::env::current_dir()?.join("iskra-bench.txt");
        std::fs::write(&file, &report)?;
        println!("Отчёт сохранён: {}", file.display());
        println!("Нажми Enter, чтобы закрыть.");
        let _ = std::io::stdin().read_line(&mut String::new());
        Ok(())
    }
}
