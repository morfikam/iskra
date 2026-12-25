//! Память, процессор и видеокарта по отдельным процессам.
//! Общий код диспетчера задач и программы сравнения.

#![allow(dead_code)]

#[derive(Clone, Copy, Default, Debug)]
pub struct Usage {
    /// Память, которая принадлежит только этому процессу. Диспетчер задач Windows показывает её же.
    pub memory: u64,
    /// Потраченное процессорное время, мкс.
    pub cpu: u64,
}

pub fn cores() -> f64 {
    std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64)
}

#[cfg(target_os = "linux")]
mod system {
    use super::Usage;
    use std::fs::read_to_string;

    pub fn usage(pid: u32) -> Option<Usage> {
        let rollup = read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
        let pss = rollup.lines().find_map(|l| l.strip_prefix("Pss:"))?;
        let kb: u64 = pss.split_whitespace().next()?.parse().ok()?;
        let stat = read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
        let ticks = fields[11].parse::<u64>().ok()? + fields[12].parse::<u64>().ok()?;
        Some(Usage { memory: kb * 1024, cpu: ticks * 10_000 })
    }

    pub fn memory_load() -> u32 {
        let info = read_to_string("/proc/meminfo").unwrap_or_default();
        let get = |k: &str| {
            info.lines()
                .find_map(|l| l.strip_prefix(k))
                .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
                .unwrap_or(0)
        };
        let total = get("MemTotal:").max(1);
        (100 - get("MemAvailable:") * 100 / total) as u32
    }

    pub fn children(root: u32) -> Vec<u32> {
        let mut pairs = vec![];
        for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
            let Ok(stat) = read_to_string(format!("/proc/{pid}/stat")) else { continue };
            let parent = stat.rsplit_once(')').and_then(|s| s.1.split_whitespace().nth(1)?.parse().ok());
            pairs.push((pid, parent.unwrap_or(0u32)));
        }
        let mut all = vec![root];
        let mut i = 0;
        while i < all.len() {
            let parent = all[i];
            all.extend(pairs.iter().filter(|p| p.1 == parent).map(|p| p.0));
            i += 1;
        }
        all
    }

    /// На Linux не измеряем.
    pub struct Gpu;
    impl Gpu {
        pub fn new() -> Option<Self> {
            None
        }
        pub fn read(&mut self) -> std::collections::HashMap<u32, f64> {
            Default::default()
        }
    }
}

#[cfg(windows)]
mod system {
    use super::Usage;
    use std::collections::HashMap;
    use windows::{
        core::{w, PWSTR},
        Win32::{
            Foundation::{CloseHandle, FILETIME, HANDLE},
            System::{
                Performance::{
                    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
                    PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
                },
                ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2},
                SystemInformation::{GetSystemTimeAsFileTime, GlobalMemoryStatusEx, MEMORYSTATUSEX},
                Threading::{GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
            },
        },
    };

    fn ticks(t: FILETIME) -> u64 {
        (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
    }

    fn times(process: HANDLE) -> Option<(u64, u64)> {
        let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
        unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
        Some((ticks(created), ticks(kernel) + ticks(user)))
    }

    pub fn usage(pid: u32) -> Option<Usage> {
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let cpu = times(process).map(|t| t.1 / 10);
            let mut info = PROCESS_MEMORY_COUNTERS_EX2::default();
            let pointer = &mut info as *mut _ as *mut PROCESS_MEMORY_COUNTERS;
            let mut size = std::mem::size_of_val(&info) as u32;
            let mut memory = K32GetProcessMemoryInfo(process, pointer, size)
                .as_bool()
                .then_some(info.PrivateWorkingSetSize as u64);
            if memory.is_none() || memory == Some(0) {
                // Старые версии Windows не знают это поле, берём ближайшее.
                size = std::mem::size_of::<windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX>() as u32;
                memory = K32GetProcessMemoryInfo(process, pointer, size)
                    .as_bool()
                    .then_some((info.PagefileUsage as u64).min(info.WorkingSetSize as u64));
            }
            let _ = CloseHandle(process);
            Some(Usage { memory: memory?, cpu: cpu? })
        }
    }

    pub fn memory_load() -> u32 {
        let mut status = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        match unsafe { GlobalMemoryStatusEx(&mut status) } {
            Ok(()) => status.dwMemoryLoad,
            Err(_) => 0,
        }
    }

    /// Сколько миллисекунд прошло с создания нашего процесса.
    pub fn since_start() -> u64 {
        let now = ticks(unsafe { GetSystemTimeAsFileTime() });
        let created = times(unsafe { GetCurrentProcess() }).map_or(now, |t| t.0);
        now.saturating_sub(created) / 10_000
    }

    /// Счётчики видеокарты. Сумма по движкам GPU для каждого процесса.
    pub struct Gpu {
        query: PDH_HQUERY,
        counter: PDH_HCOUNTER,
    }

    impl Gpu {
        pub fn new() -> Option<Self> {
            unsafe {
                let (mut query, mut counter) = Default::default();
                if PdhOpenQueryW(None, 0, &mut query) != 0 {
                    return None;
                }
                let path = w!("\\GPU Engine(*)\\Utilization Percentage");
                if PdhAddEnglishCounterW(query, path, 0, &mut counter) != 0 {
                    PdhCloseQuery(query);
                    return None;
                }
                PdhCollectQueryData(query);
                Some(Self { query, counter })
            }
        }

        pub fn read(&mut self) -> HashMap<u32, f64> {
            let mut result = HashMap::new();
            unsafe {
                if PdhCollectQueryData(self.query) != 0 {
                    return result;
                }
                let (mut size, mut count) = (0u32, 0u32);
                PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, None);
                if size == 0 {
                    return result;
                }
                // u64, чтобы память была выровнена под структуру.
                let mut buffer = vec![0u64; size as usize / 8 + 1];
                let items = buffer.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
                if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items)) != 0 {
                    return result;
                }
                for item in std::slice::from_raw_parts(items, count as usize) {
                    let name = PWSTR(item.szName.0).to_string().unwrap_or_default();
                    // pid_1234_luid_..._engtype_3D
                    let pid = name.strip_prefix("pid_").and_then(|n| n.split('_').next()?.parse().ok());
                    if let Some(pid) = pid {
                        *result.entry(pid).or_default() += item.FmtValue.Anonymous.doubleValue;
                    }
                }
            }
            result
        }
    }

    impl Drop for Gpu {
        fn drop(&mut self) {
            unsafe { PdhCloseQuery(self.query) };
        }
    }
}

pub use system::*;

#[cfg(test)]
mod tests {
    #[test]
    fn measures_itself() {
        let pid = std::process::id();
        let before = super::usage(pid).unwrap();
        let block = vec![1u8; 40 << 20];
        let mut x = 0u64;
        for i in 0..200_000_000u64 {
            x = x.wrapping_add(std::hint::black_box(i));
        }
        let after = super::usage(pid).unwrap();
        std::hint::black_box((&block, x));
        assert!(after.memory > before.memory + (30 << 20), "{before:?} {after:?}");
        assert!(after.cpu > before.cpu, "{before:?} {after:?}");
        assert!((1..=100).contains(&super::memory_load()));
    }
}
