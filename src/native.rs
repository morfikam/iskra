//! То, для чего в Windows нужен прямой доступ к WebView2.

use crate::{grab, Blocking, MenuItem, Picked, Process};
use std::{
    cell::RefCell,
    collections::{hash_map::DefaultHasher, HashMap},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    rc::Rc,
};
use tao::{platform::windows::WindowExtWindows, window::Window};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, ContextMenuRequestedEventHandler, CustomItemSelectedEventHandler, DevToolsProtocolEventReceivedEventHandler, FocusChangedEventHandler, ZoomFactorChangedEventHandler, CallDevToolsProtocolMethodCompletedHandler, IsDocumentPlayingAudioChangedEventHandler, BytesReceivedChangedEventHandler, DownloadStartingEventHandler, GetProcessExtendedInfosCompletedHandler,
    Microsoft::Web::WebView2::Win32::*, ProcessFailedEventHandler, TrySuspendCompletedHandler,
    WebResourceRequestedEventHandler,
};
use windows::{
    core::{Interface, BOOL, HSTRING, PWSTR},
    Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, RECT},
        Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn, GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
        System::Threading::{
            CreateEventW, CreateMutexW, GetCurrentProcess, OpenProcess, SetEvent, SetPriorityClass,
            WaitForSingleObject, BELOW_NORMAL_PRIORITY_CLASS, INFINITE, NORMAL_PRIORITY_CLASS,
            PROCESS_SET_INFORMATION,
        },
        UI::{
            Accessibility::{SetWinEventHook, HWINEVENTHOOK},
            Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT},
            WindowsAndMessaging::{
                AllowSetForegroundWindow, GetClassNameW, GetForegroundWindow, GetWindowRect,
                GetWindowThreadProcessId, MessageBoxW, SetWindowPos, ASFW_ANY, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, EVENT_SYSTEM_FOREGROUND, MB_ICONERROR,
                MB_OK, WINEVENT_OUTOFCONTEXT,
            },
        },
    },
};
use wry::{MemoryUsageLevel, WebView, WebViewExtWindows};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Crash {
    /// Упал процесс страницы.
    Page,
    /// Страница перестала отвечать.
    Hung,
    /// Упал весь движок.
    Browser,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fullscreen {
    None,
    /// Полноэкранная программа на другом мониторе.
    Elsewhere,
    /// Закрывает наше окно.
    OverUs,
}

pub fn show_error(text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Qenix"), MB_OK | MB_ICONERROR);
    }
}

/// Горячие клавиши до того, как их увидит страница. В отличие от inject.js работает
/// и внутри встроенных фреймов, и на страницах с ошибкой загрузки.
pub fn on_shortcut(view: &WebView, send: impl Fn(String) + 'static) {
    let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        unsafe {
            let mut kind = Default::default();
            args.KeyEventKind(&mut kind)?;
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
            {
                return Ok(());
            }
            let mut key = 0;
            args.VirtualKey(&mut key)?;
            let mut status = Default::default();
            args.PhysicalKeyStatus(&mut status)?;
            let down = |vk: u16| GetKeyState(vk as i32) < 0;
            let found = shortcut(key, down(VK_CONTROL.0), down(VK_SHIFT.0), down(VK_MENU.0));
            if let Some(what) = found {
                args.SetHandled(true)?;
                if !status.WasKeyDown.as_bool() || what == "next" || what == "prev" {
                    send(what);
                }
            }
        }
        Ok(())
    }));
    let mut token = Default::default();
    if let Err(error) = unsafe { view.controller().add_AcceleratorKeyPressed(&handler, &mut token) } {
        eprintln!("горячие клавиши недоступны: {error}");
    }
}

/// `key` это виртуальный код Windows; для букв он не зависит от русской раскладки.
fn shortcut(key: u32, ctrl: bool, shift: bool, alt: bool) -> Option<String> {
    const TAB: u32 = 0x09;
    const ESCAPE: u32 = 0x1B;
    const LEFT: u32 = 0x25;
    const RIGHT: u32 = 0x27;
    const F6: u32 = 0x75;
    const F8: u32 = 0x77;
    const F9: u32 = 0x78;
    let what = match (ctrl, shift, alt) {
        (true, false, false) => match char::from_u32(key)? {
            _ if key == TAB => "next",
            'T' => "new",
            'W' => "close",
            'L' => "address",
            'D' => "bookmark",
            'H' => "history",
            'B' => "bookmarks",
            'K' => "ai",
            'J' => "downloads",
            'E' => "commands",
            // Обычный ноль и ноль на цифровой клавиатуре.
            '0' | '\u{60}' => "zoom0",
            digit @ '1'..='9' => return Some(format!("tab{digit}")),
            _ => return None,
        },
        (true, true, false) if key == TAB => "prev",
        (true, true, false) if key == 'T' as u32 => "reopen",
        (true, true, false) if key == 'N' as u32 => "private",
        (false, false, true) if key == LEFT => "back",
        (false, false, true) if key == RIGHT => "forward",
        (false, false, false) if key == F6 => "address",
        (false, false, false) if key == F8 => "split",
        (false, false, false) if key == F9 => "reader",
        (false, true, false) if key == ESCAPE => "tasks",
        _ => return None,
    };
    Some(what.into())
}

/// Играет ли на странице звук: такие вкладки не усыпляем.
pub fn is_playing(view: &WebView) -> bool {
    let mut playing = Default::default();
    view.webview()
        .cast::<ICoreWebView2_8>()
        .and_then(|v| unsafe { v.IsDocumentPlayingAudio(&mut playing) })
        .is_ok()
        && playing.as_bool()
}

/// Обрывает запросы к рекламным доменам. Картинки, шрифты и стили обычных сайтов проходят мимо:
/// проверяются только скрипты и фоновые запросы, а также всё, что идёт на встроенный список доменов.
pub fn block_ads(view: &WebView, state: Rc<Blocking>, blocked: impl Fn() + 'static) {
    let page = view.webview();
    let environment = view.environment();
    let newer = page.cast::<ICoreWebView2_22>().ok();
    let watch = |pattern: &str, context| {
        let pattern = HSTRING::from(pattern);
        unsafe {
            let _ = match &newer {
                // Видит и запросы из встроенных фреймов, где реклама обычно и живёт.
                Some(page) => page.AddWebResourceRequestedFilterWithRequestSourceKinds(
                    &pattern,
                    context,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                ),
                None => page.AddWebResourceRequestedFilter(&pattern, context),
            };
        }
    };
    for context in [
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
    ] {
        watch("*", context);
    }
    for domain in crate::blocker::builtin() {
        watch(&format!("*://*{domain}/*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE);
    }
    let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        if !state.on.get() {
            return Ok(());
        }
        unsafe {
            let request = args.Request()?;
            let mut context = Default::default();
            args.ResourceContext(&mut context)?;
            let kind = match context {
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => {
                    // Саму страницу не трогаем, только встроенные в неё фреймы с рекламой.
                    let mut target = PWSTR::null();
                    let known = request.Headers()?.GetHeader(&HSTRING::from("Sec-Fetch-Dest"), &mut target).is_ok();
                    if !known || webview2_com::take_pwstr(target) != "iframe" {
                        return Ok(());
                    }
                    "sub_frame"
                }
                _ => "xmlhttprequest",
            };
            let mut uri = PWSTR::null();
            request.Uri(&mut uri)?;
            if crate::blocker::is_blocked(&webview2_com::take_pwstr(uri), &state.page.borrow(), kind) {
                let response = environment.CreateWebResourceResponse(
                    None,
                    403,
                    &HSTRING::from("Blocked"),
                    &HSTRING::new(),
                )?;
                args.SetResponse(&response)?;
                blocked();
            }
        }
        Ok(())
    }));
    let mut token = Default::default();
    if let Err(error) = unsafe { page.add_WebResourceRequested(&handler, &mut token) } {
        eprintln!("блокировщик недоступен: {error}");
    }
}

/// Скачивает файл средствами Windows. Сертификат проверяет система.
pub fn download(url: &str, file: &Path) -> bool {
    use windows::Win32::System::Com::Urlmon::URLDownloadToFileW;
    unsafe { URLDownloadToFileW(None, &HSTRING::from(url), &HSTRING::from(file), 0, None) }.is_ok()
}

/// Меняет текстовое значение в разделе пользователя. Сам раздел не создаёт.
fn registry(path: &str, name: &str, text: &str) -> bool {
    use windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ};
    let mut key = HKEY::default();
    let text: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, KEY_SET_VALUE, &mut key).is_err() {
            return false;
        }
        let done = RegSetValueExW(key, &HSTRING::from(name), None, REG_SZ, Some(&text)).is_ok();
        let _ = RegCloseKey(key);
        done
    }
}

/// Раздел в списке приложений Windows. Остался от прежнего названия, чтобы обновления не создавали второй.
const UNINSTALL: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Iskra";

/// Пишет новую версию в список приложений Windows. Если Qenix не устанавливали, строки там нет.
pub fn note_version(version: &str) {
    registry(UNINSTALL, "DisplayVersion", version);
}

/// Раньше браузер назывался «Искра». После обновления меняет имя ярлыков и записей в Windows.
pub fn rename_old() {
    let places = [dirs::desktop_dir(), dirs::data_dir().map(|d| d.join("Microsoft\\Windows\\Start Menu\\Programs"))];
    let any = rename_links(&places.into_iter().flatten().collect::<Vec<_>>());
    registry(UNINSTALL, "DisplayName", crate::APP_NAME);
    registry("Software\\Clients\\StartMenuInternet\\Iskra", "", crate::APP_NAME);
    registry("Software\\Clients\\StartMenuInternet\\Iskra\\Capabilities", "ApplicationName", crate::APP_NAME);
    registry("Software\\Classes\\IskraHTML", "", "Страница Qenix");
    // Просим Windows перечитать значки.
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    if any {
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }
}

/// Был ли хоть один ярлык со старым именем.
fn rename_links(folders: &[PathBuf]) -> bool {
    let mut any = false;
    for folder in folders {
        let (old, new) = (folder.join("Искра.lnk"), folder.join("Qenix.lnk"));
        if old.is_file() {
            any |= if new.exists() { std::fs::remove_file(old) } else { std::fs::rename(old, new) }.is_ok();
        }
    }
    any
}

/// Имя, под которым Windows знает приложение из Microsoft Store. `None`: браузер поставлен обычным способом.
pub fn store_id() -> Option<String> {
    use windows::{core::PWSTR, Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName};
    let (mut name, mut length) = ([0u16; 256], 256u32);
    let result = unsafe { GetCurrentPackageFamilyName(&mut length, Some(PWSTR(name.as_mut_ptr()))) };
    // `App` это имя программы внутри пакета, оно задано в `store/AppxManifest.xml`.
    (result.is_ok() && length > 1).then(|| format!("{}!App", String::from_utf16_lossy(&name[..length as usize - 1])))
}

/// Открывает настройки Windows, где выбирают браузер по умолчанию.
pub fn choose_default() {
    // Приложение из Microsoft Store Windows знает по другому имени.
    let who = store_id().map_or("registeredAppUser=Iskra".into(), |id| format!("registeredAUMID={id}"));
    let _ = std::process::Command::new("explorer.exe").arg(format!("ms-settings:defaultapps?{who}")).spawn();
}

/// Открывает папку и выделяет в ней файл. Сам файл не запускает.
pub fn reveal(file: &Path) {
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new("explorer.exe");
    if file.is_dir() {
        command.arg(file);
    } else {
        command.raw_arg(format!("/select,\"{}\"", file.display()));
    }
    let _ = command.spawn();
}

fn protocol(page: &ICoreWebView2, method: &str, parameters: &str, done: impl FnOnce() + 'static) {
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |_, _| {
        done();
        Ok(())
    }));
    let _ = unsafe { page.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(parameters), &handler) };
}

/// Выполняет скрипт так, будто на странице только что нажали кнопку: без этого движок не даст скачать словарь перевода.
pub fn run_pressed(view: &WebView, script: &str) {
    let parameters = serde_json::json!({ "expression": script, "userGesture": true }).to_string();
    protocol(&view.webview(), "Runtime.evaluate", &parameters, || {});
}

/// Скачивает файл по адресу средствами самой страницы. Что делать с ответом, решает grab.rs.
pub fn grab(view: &WebView, url: &str, from: &str, refused: impl Fn() + 'static) {
    let page = view.webview().clone();
    let Ok(receiver) = (unsafe { page.GetDevToolsProtocolEventReceiver(&HSTRING::from("Fetch.requestPaused")) }) else {
        return refused();
    };
    let wanted = RefCell::new(vec![url.to_string()]);
    let token = Rc::new(std::cell::Cell::new(0i64));
    let (own, subscription) = (receiver.clone(), token.clone());
    let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |page, args| {
        let (Some(page), Some(args)) = (page, args) else { return Ok(()) };
        let mut json = PWSTR::null();
        unsafe { args.ParameterObjectAsJson(&mut json)? };
        let Ok(event) = serde_json::from_str(&webview2_com::take_pwstr(json)) else { return Ok(()) };
        let answer = grab::answer(&event, &mut wanted.borrow_mut());
        let (next, done) = (page.clone(), answer.done);
        protocol(&page, answer.method, &answer.parameters.to_string(), move || {
            if done {
                protocol(&next, "Fetch.disable", "{}", || {});
            }
        });
        if done {
            let _ = unsafe { own.remove_DevToolsProtocolEventReceived(subscription.get()) };
        }
        if answer.refused {
            refused();
        }
        Ok(())
    }));
    let mut value = 0;
    if unsafe { receiver.add_DevToolsProtocolEventReceived(&handler, &mut value) }.is_err() {
        return;
    }
    token.set(value);
    let go = serde_json::json!({ "url": url, "referrer": from }).to_string();
    let target = page.clone();
    let watch = r#"{"patterns":[{"urlPattern":"*","resourceType":"Document","requestStage":"Response"}]}"#;
    protocol(&page, "Fetch.enable", watch, move || protocol(&target, "Page.navigate", &go, || {}));
}

/// Сообщает, что клавиатуру получила эта страница: так узнаём, какой из двух рядом пользуются.
pub fn on_focus(view: &WebView, got: impl Fn() + 'static) {
    let handler = FocusChangedEventHandler::create(Box::new(move |_, _| {
        got();
        Ok(())
    }));
    let _ = unsafe { view.controller().add_GotFocus(&handler, &mut Default::default()) };
}

/// Сообщает новый масштаб страницы, в том числе от Ctrl и колёсика.
pub fn on_zoom(view: &WebView, changed: impl Fn(f64) + 'static) {
    let controller = view.controller();
    let handler = ZoomFactorChangedEventHandler::create(Box::new(move |controller, _| {
        let mut factor = 1.0;
        if let Some(controller) = controller {
            unsafe { controller.ZoomFactor(&mut factor)? };
            changed(factor);
        }
        Ok(())
    }));
    let _ = unsafe { controller.add_ZoomFactorChanged(&handler, &mut Default::default()) };
}

/// Добавляет наши пункты в обычное меню страницы.
pub fn on_page_menu(view: &WebView, picked: impl Fn(Picked) + 'static) {
    let Ok(page) = view.webview().cast::<ICoreWebView2_11>() else { return };
    let Ok(environment) = view.environment().cast::<ICoreWebView2Environment9>() else { return };
    let picked: Rc<dyn Fn(Picked)> = Rc::new(picked);
    let handler = ContextMenuRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        unsafe {
            let target = args.ContextMenuTarget()?;
            let text = |has: windows::core::Result<()>, flag: BOOL, read: &dyn Fn(*mut PWSTR) -> windows::core::Result<()>| {
                let mut value = PWSTR::null();
                (has.is_ok() && flag.as_bool() && read(&mut value).is_ok()).then(|| webview2_com::take_pwstr(value)).unwrap_or_default()
            };
            let mut flag = BOOL(0);
            let has = target.HasSelection(&mut flag);
            let selection = text(has, flag, &|v| target.SelectionText(v));
            let mut flag = BOOL(0);
            let has = target.HasSourceUri(&mut flag);
            let source = text(has, flag, &|v| target.SourceUri(v));
            let mut flag = BOOL(0);
            let has = target.HasLinkUri(&mut flag);
            let link = text(has, flag, &|v| target.LinkUri(v));
            let mut kind = Default::default();
            target.Kind(&mut kind)?;

            let item = |name: &str, what: Option<Picked>| -> windows::core::Result<ICoreWebView2ContextMenuItem> {
                let style = if what.is_some() { COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND } else { COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU };
                let item = environment.CreateContextMenuItem(&HSTRING::from(name), None, style)?;
                if let Some(what) = what {
                    let picked = picked.clone();
                    let chosen = CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
                        picked(what.clone());
                        Ok(())
                    }));
                    item.add_CustomItemSelected(&chosen, &mut Default::default())?;
                }
                Ok(item)
            };
            let mut ours = vec![];
            if !selection.trim().is_empty() {
                let ask = item("Спросить ИИ", None)?;
                let inner = ask.Children()?;
                for (i, (name, kind)) in crate::QUESTIONS.iter().enumerate() {
                    inner.InsertValueAtIndex(i as u32, &item(name, Some(Picked::Ask(kind, selection.clone())))?)?;
                }
                ours.push(ask);
            }
            if grab::address(&source).is_some() {
                let name = match kind {
                    COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_IMAGE => "Скачать картинку",
                    COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_VIDEO => "Скачать видео",
                    _ => "Скачать звук",
                };
                ours.push(item(name, Some(Picked::Save(source)))?);
            }
            if grab::address(&link).is_some() {
                let private = item("Открыть в приватном окне", Some(Picked::Private(link)))?;
                // Приватное окно идёт сразу после обычного.
                let items = args.MenuItems()?;
                let mut count = 0;
                items.Count(&mut count)?;
                let mut place = None;
                for i in 0..count {
                    let mut name = PWSTR::null();
                    items.GetValueAtIndex(i)?.Name(&mut name)?;
                    if webview2_com::take_pwstr(name) == "openLinkInNewWindow" {
                        place = Some(i + 1);
                    }
                }
                match place {
                    Some(i) => items.InsertValueAtIndex(i, &private)?,
                    None => ours.push(private),
                }
            }
            if !ours.is_empty() {
                let items = args.MenuItems()?;
                ours.push(environment.CreateContextMenuItem(&HSTRING::new(), None, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR)?);
                for (i, item) in ours.iter().enumerate() {
                    items.InsertValueAtIndex(i as u32, item)?;
                }
            }
        }
        Ok(())
    }));
    let _ = unsafe { page.add_ContextMenuRequested(&handler, &mut Default::default()) };
}

/// Работает ли ещё процесс.
pub fn alive(pid: u32) -> bool {
    use windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION;
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.map(|h| unsafe { drop(CloseHandle(h)) }).is_ok()
}

/// Контекстное меню системы: оно рисуется поверх страниц, в отличие от нашего интерфейса.
pub fn menu(window: &Window, items: &[MenuItem]) -> Option<u32> {
    use windows::Win32::{
        Foundation::POINT,
        UI::WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, SetForegroundWindow, TrackPopupMenu, HMENU,
            MF_POPUP, MF_SEPARATOR, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON,
        },
    };
    unsafe fn fill(items: &[MenuItem]) -> windows::core::Result<HMENU> {
        let menu = CreatePopupMenu()?;
        for item in items {
            match item {
                MenuItem::Item(id, text) => AppendMenuW(menu, MF_STRING, *id as usize, &HSTRING::from(text.replace('&', "&&")))?,
                MenuItem::Sub(text, inner) => {
                    AppendMenuW(menu, MF_POPUP, fill(inner)?.0 as usize, &HSTRING::from(text.replace('&', "&&")))?
                }
                MenuItem::Line => AppendMenuW(menu, MF_SEPARATOR, 0, None)?,
            }
        }
        Ok(menu)
    }
    unsafe {
        let menu = fill(items).ok()?;
        let owner = HWND(window.hwnd() as _);
        let mut at = POINT::default();
        GetCursorPos(&mut at).ok()?;
        // Без этого меню не закроется щелчком мимо него.
        let _ = SetForegroundWindow(owner);
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, None, owner, None);
        let _ = DestroyMenu(menu);
        (chosen.0 != 0).then_some(chosen.0 as u32)
    }
}

/// Тёмный вид. `on` просит у сайта тёмную тему, `paint` велит движку самому пересчитать цвета светлой страницы.
pub fn force_dark(view: &WebView, on: bool, paint: bool) {
    let scheme = if on { r#"{"features":[{"name":"prefers-color-scheme","value":"dark"}]}"# } else { r#"{"features":[]}"# };
    let dark = if paint { r#"{"enabled":true}"# } else { "{}" };
    for (method, parameters) in [("Emulation.setEmulatedMedia", scheme), ("Emulation.setAutoDarkModeOverride", dark)] {
        let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
        let _ = unsafe {
            view.webview().CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(parameters), &done)
        };
    }
}

/// Сообщает, когда на странице появляется или пропадает звук, каким бы способом сайт его ни играл.
pub fn on_audio(view: &WebView, changed: impl Fn(bool) + 'static) {
    let Ok(page) = view.webview().cast::<ICoreWebView2_8>() else { return };
    let handler = IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |page, _| {
        if let Some(page) = page.and_then(|p| p.cast::<ICoreWebView2_8>().ok()) {
            let mut playing = Default::default();
            unsafe { page.IsDocumentPlayingAudio(&mut playing)? };
            changed(playing.as_bool());
        }
        Ok(())
    }));
    let _ = unsafe { page.add_IsDocumentPlayingAudioChanged(&handler, &mut Default::default()) };
}

/// Разрешает движку предлагать сохранение паролей. Хранит и шифрует их он сам.
pub fn offer_passwords(view: &WebView, on: bool) {
    let settings = unsafe { view.webview().Settings() }.and_then(|s| s.cast::<ICoreWebView2Settings4>());
    if let Ok(settings) = settings {
        let _ = unsafe { settings.SetIsPasswordAutosaveEnabled(on) };
    }
}

fn crypt(bytes: &[u8], lock: bool) -> Option<Vec<u8>> {
    use windows::Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB},
    };
    let input = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if lock {
            CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output).ok()?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output).ok()?;
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        // Расшифрованное затираем, прежде чем вернуть память системе.
        std::ptr::write_bytes(output.pbData, 0, output.cbData as usize);
        LocalFree(Some(HLOCAL(output.pbData as _)));
        Some(result)
    }
}

/// Шифрует данные ключом учётной записи Windows.
pub fn protect(bytes: &[u8]) -> Option<Vec<u8>> {
    crypt(bytes, true)
}

pub fn unprotect(bytes: &[u8]) -> Option<Vec<u8>> {
    crypt(bytes, false)
}

/// Обрезает страницу до прямоугольника (отступ слева, ширина, высота) со скруглёнными
/// нижними углами. `None` снимает обрезку.
pub fn clip(view: &WebView, shape: Option<(i32, i32, i32, i32)>) {
    unsafe {
        let region = shape.map(|(left, width, height, radius)| {
            // Верхние углы уходят за край, поэтому остаются прямыми.
            CreateRoundRectRgn(left, -2 * radius, left + width + 1, height + 1, 2 * radius, 2 * radius)
        });
        SetWindowRgn(view.hwnd(), region, true);
    }
}

/// Поднимает страницу над остальными.
pub fn raise(view: &WebView) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    let _ = unsafe { SetWindowPos(view.hwnd(), Some(HWND_TOP), 0, 0, 0, 0, flags) };
}

thread_local! {
    static OPERATIONS: RefCell<HashMap<PathBuf, ICoreWebView2DownloadOperation>> = RefCell::new(HashMap::new());
}

/// Сообщает, сколько уже скачано: путь, получено, всего (0, если сайт не сказал).
pub fn on_progress(view: &WebView, report: impl Fn(PathBuf, u64, u64) + 'static) {
    let Ok(page) = view.webview().cast::<ICoreWebView2_4>() else { return };
    let report = Rc::new(report);
    let handler = DownloadStartingEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        unsafe {
            let operation = args.DownloadOperation()?;
            let mut path = PWSTR::null();
            args.ResultFilePath(&mut path)?;
            let path = PathBuf::from(webview2_com::take_pwstr(path));
            OPERATIONS.with_borrow_mut(|all| all.insert(path.clone(), operation.clone()));
            let report = report.clone();
            let progress = BytesReceivedChangedEventHandler::create(Box::new(move |operation, _| {
                if let Some(operation) = operation {
                    let (mut got, mut all) = (0, 0);
                    operation.BytesReceived(&mut got)?;
                    let _ = operation.TotalBytesToReceive(&mut all);
                    report(path.clone(), got.max(0) as u64, all.max(0) as u64);
                }
                Ok(())
            }));
            operation.add_BytesReceivedChanged(&progress, &mut Default::default())?;
        }
        Ok(())
    }));
    let _ = unsafe { page.add_DownloadStarting(&handler, &mut Default::default()) };
}

pub fn forget_download(path: &Path) {
    OPERATIONS.with_borrow_mut(|all| all.remove(path));
}

pub fn cancel_download(path: &Path) {
    if let Some(operation) = OPERATIONS.with_borrow_mut(|all| all.remove(path)) {
        let _ = unsafe { operation.Cancel() };
    }
}

/// Сообщает о падениях и зависаниях процессов движка.
pub fn on_crash(view: &WebView, report: impl Fn(Crash) + 'static) {
    let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = Default::default();
        unsafe { args.ProcessFailedKind(&mut kind)? };
        match kind {
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => report(Crash::Browser),
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => report(Crash::Page),
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE => report(Crash::Hung),
            // Остальные процессы движок перезапускает сам.
            _ => {}
        }
        Ok(())
    }));
    let mut token = Default::default();
    let _ = unsafe { view.webview().add_ProcessFailed(&handler, &mut token) };
}

/// Останавливает скрипты и таймеры скрытой страницы. Движок сам разбудит её при показе.
pub fn freeze(view: &WebView, done: impl FnOnce(bool) + 'static) {
    let handler = TrySuspendCompletedHandler::create(Box::new(move |result, ok| {
        done(result.is_ok() && bool::from(ok));
        Ok(())
    }));
    if let Ok(page) = view.webview().cast::<ICoreWebView2_3>() {
        let _ = unsafe { page.TrySuspend(&handler) };
    }
}

/// Будит замороженную страницу, не показывая её.
pub fn wake(view: &WebView) {
    if let Ok(page) = view.webview().cast::<ICoreWebView2_3>() {
        let _ = unsafe { page.Resume() };
    }
}

/// Просит движок сбросить кэши страницы.
pub fn set_low_memory(view: &WebView, low: bool) {
    let _ = view.set_memory_usage_level(if low { MemoryUsageLevel::Low } else { MemoryUsageLevel::Normal });
}

pub fn frame_id(view: &WebView) -> u32 {
    let mut id = 0;
    if let Ok(page) = view.webview().cast::<ICoreWebView2_20>() {
        let _ = unsafe { page.FrameId(&mut id) };
    }
    id
}

/// Список процессов движка и страниц, которые в них живут.
pub fn processes(view: &WebView, done: impl FnOnce(Vec<Process>) + 'static) {
    let Ok(environment) = view.environment().cast::<ICoreWebView2Environment13>() else {
        return done(plain_processes(view));
    };
    let handler = GetProcessExtendedInfosCompletedHandler::create(Box::new(move |_, list| {
        let mut result = vec![];
        if let Some(list) = list {
            unsafe {
                let mut count = 0;
                list.Count(&mut count)?;
                for i in 0..count {
                    let item = list.GetValueAtIndex(i)?;
                    let mut process = describe(&item.ProcessInfo()?)?;
                    if let Ok(frames) = item.AssociatedFrameInfos().and_then(|f| f.GetIterator()) {
                        let mut more = BOOL(0);
                        frames.HasCurrent(&mut more)?;
                        while more.as_bool() {
                            if let Some(root) = root_frame(frames.GetCurrent()?) {
                                if !process.frames.contains(&root) {
                                    process.frames.push(root);
                                }
                            }
                            frames.MoveNext(&mut more)?;
                        }
                    }
                    result.push(process);
                }
            }
        }
        done(result);
        Ok(())
    }));
    let _ = unsafe { environment.GetProcessExtendedInfos(&handler) };
}

/// Для старых версий WebView2: процессы без привязки к вкладкам.
fn plain_processes(view: &WebView) -> Vec<Process> {
    let mut result = vec![];
    let list = view
        .environment()
        .cast::<ICoreWebView2Environment8>()
        .and_then(|e| unsafe { e.GetProcessInfos() });
    if let Ok(list) = list {
        unsafe {
            let mut count = 0;
            let _ = list.Count(&mut count);
            for i in 0..count {
                result.extend(list.GetValueAtIndex(i).and_then(|p| describe(&p)));
            }
        }
    }
    result
}

unsafe fn describe(info: &ICoreWebView2ProcessInfo) -> windows::core::Result<Process> {
    let (mut pid, mut kind) = (0, Default::default());
    info.ProcessId(&mut pid)?;
    info.Kind(&mut kind)?;
    let kind = match kind {
        COREWEBVIEW2_PROCESS_KIND_BROWSER => "Ядро движка",
        COREWEBVIEW2_PROCESS_KIND_RENDERER => "Страница",
        COREWEBVIEW2_PROCESS_KIND_GPU => "Видеокарта",
        COREWEBVIEW2_PROCESS_KIND_UTILITY => "Служба (сеть, звук, хранилище)",
        _ => "Вспомогательный",
    };
    Ok(Process { pid: pid as u32, kind, frames: vec![] })
}

/// Встроенные фреймы относим к вкладке, в которой они находятся.
unsafe fn root_frame(mut frame: ICoreWebView2FrameInfo) -> Option<u32> {
    let mut id = 0;
    loop {
        let details = frame.cast::<ICoreWebView2FrameInfo2>().ok()?;
        details.FrameId(&mut id).ok()?;
        match details.ParentFrameInfo() {
            Ok(parent) => frame = parent,
            Err(_) => return Some(id),
        }
    }
}

thread_local! {
    static ON_FOREGROUND: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

/// Вызывает `changed`, когда на передний план выходит другое окно. Это событие системы,
/// постоянно опрашивать ничего не нужно.
pub fn watch_foreground(changed: impl Fn() + 'static) {
    unsafe extern "system" fn hook(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
        ON_FOREGROUND.with_borrow(|f| {
            if let Some(f) = f {
                f()
            }
        });
    }
    ON_FOREGROUND.set(Some(Box::new(changed)));
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(hook),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
    }
}

/// Занимает ли чужая программа весь экран: так работают и игры в окне без рамки.
pub fn fullscreen_app(window: &Window) -> Fullscreen {
    unsafe {
        let front = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(front, Some(&mut pid));
        if front.is_invalid() || pid == std::process::id() {
            return Fullscreen::None;
        }
        // Рабочий стол тоже занимает весь экран.
        let mut name = [0u16; 64];
        let length = GetClassNameW(front, &mut name) as usize;
        if matches!(String::from_utf16_lossy(&name[..length]).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return Fullscreen::None;
        }
        let monitor = MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut rect = RECT::default();
        if !GetMonitorInfoW(monitor, &mut info).as_bool() || GetWindowRect(front, &mut rect).is_err() {
            return Fullscreen::None;
        }
        let screen = info.rcMonitor;
        // У обычного развёрнутого окна границы выходят за экран со всех сторон, но панель
        // задач оно не закрывает. Игра совпадает с экраном точно.
        if rect != screen {
            return Fullscreen::None;
        }
        let ours = MonitorFromWindow(HWND(window.hwnd() as _), MONITOR_DEFAULTTONEAREST);
        if ours == monitor {
            Fullscreen::OverUs
        } else {
            Fullscreen::Elsewhere
        }
    }
}

/// Уступает процессор игре: понижает приоритет оболочки и ядра движка.
pub fn lower_priority(view: &WebView, low: bool) {
    let class = if low { BELOW_NORMAL_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS };
    unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), class);
        let mut pid = 0;
        if view.webview().BrowserProcessId(&mut pid).is_ok() {
            if let Ok(process) = OpenProcess(PROCESS_SET_INFORMATION, false, pid) {
                let _ = SetPriorityClass(process, class);
                let _ = CloseHandle(process);
            }
        }
    }
}

fn object_name(kind: &str, dir: &Path) -> HSTRING {
    let mut hasher = DefaultHasher::new();
    dir.hash(&mut hasher);
    HSTRING::from(format!("Local\\Iskra-{kind}-{:016x}", hasher.finish()))
}

/// Второй запуск не создаёт вторую копию (она испортила бы закладки и историю),
/// а передаёт адреса первой. Возвращает `false`, если работать должен другой экземпляр.
pub fn claim_instance(dir: &Path, addresses: &[String]) -> bool {
    unsafe {
        let mutex = CreateMutexW(None, false, &object_name("one", dir));
        // Сам mutex живёт до конца процесса, закрывать его не нужно.
        if mutex.is_err() || GetLastError() != ERROR_ALREADY_EXISTS {
            return true;
        }
        let _ = std::fs::write(dir.join("open.txt"), addresses.join("\n"));
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        if let Ok(event) = CreateEventW(None, false, false, &object_name("open", dir)) {
            let _ = SetEvent(event);
        }
        false
    }
}

/// Ждёт сигналов от повторных запусков. Поток спит в ядре и не тратит процессор.
pub fn listen(dir: &Path, opened: impl Fn(Vec<String>) + Send + 'static) {
    let (dir, name) = (dir.to_path_buf(), object_name("open", dir));
    std::thread::spawn(move || {
        let Ok(event) = (unsafe { CreateEventW(None, false, false, &name) }) else { return };
        let event: HANDLE = event;
        while unsafe { WaitForSingleObject(event, INFINITE) }.0 == 0 {
            let file = dir.join("open.txt");
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let _ = std::fs::remove_file(file);
            opened(text.lines().filter(|l| !l.is_empty()).map(String::from).collect());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc::channel, time::Duration};

    #[test]
    fn second_instance_hands_over_addresses() {
        let dir = std::env::temp_dir().join(format!("iskra-one-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(claim_instance(&dir, &[]));
        let (sender, receiver) = channel();
        listen(&dir, move |list| sender.send(list).unwrap());
        std::thread::sleep(Duration::from_millis(300));
        assert!(!claim_instance(&dir, &["a.com".into(), "привет мир".into()]));
        let got = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(got, ["a.com", "привет мир"]);
        // Другая папка данных это другой браузер.
        assert!(claim_instance(&dir.join("other"), &[]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_name_leaves_shortcuts() {
        let dir = std::env::temp_dir().join(format!("iskra-links-{}", std::process::id()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        for folder in [&a, &b] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("Искра.lnk"), "x").unwrap();
        }
        std::fs::write(b.join("Qenix.lnk"), "новый").unwrap();
        let folders = [a.clone(), b.clone(), dir.join("нет")];
        assert!(rename_links(&folders) && !rename_links(&folders));
        assert!(!a.join("Искра.lnk").exists() && !b.join("Искра.lnk").exists());
        assert_eq!(std::fs::read_to_string(a.join("Qenix.lnk")).unwrap(), "x");
        assert_eq!(std::fs::read_to_string(b.join("Qenix.lnk")).unwrap(), "новый");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ordinary_program_is_not_from_store() {
        assert_eq!(store_id(), None);
    }

    #[test]
    fn shortcuts() {
        let key = |c: char, ctrl| shortcut(c as u32, ctrl, false, false);
        assert_eq!(key('T', true).as_deref(), Some("new"));
        assert_eq!(key('5', true).as_deref(), Some("tab5"));
        assert_eq!(key('T', false), None);
        assert_eq!(shortcut(0x1B, false, true, false).as_deref(), Some("tasks"));
        // AltGr в Windows это Ctrl+Alt, он нужен для ввода символов.
        assert_eq!(shortcut('L' as u32, true, false, true), None);
    }
}
