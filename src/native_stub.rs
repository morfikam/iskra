//! Замена native.rs вне Windows. Нужна для разработки и проверки интерфейса на Linux.

#![allow(dead_code)]

use crate::{Blocking, MenuItem, Picked, Process};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};
use tao::window::Window;
use wry::WebView;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Crash {
    Page,
    Hung,
    Browser,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fullscreen {
    None,
    Elsewhere,
    OverUs,
}

pub fn show_error(_: &str) {}
pub fn on_shortcut(_: &WebView, _: impl Fn(String) + 'static) {}
pub fn block_ads(_: &WebView, _: Rc<Blocking>, _: impl Fn() + 'static) {}
pub fn download(url: &str, file: &Path) -> bool {
    std::process::Command::new("curl").args(["-fsSL", "-o"]).arg(file).arg(url).status().is_ok_and(|s| s.success())
}
pub fn note_version(_: &str) {}
pub fn rename_old() {}
pub fn store_id() -> Option<String> {
    None
}
pub fn choose_default() {}
pub fn reveal(file: &Path) {
    eprintln!("показать в папке: {}", file.display());
}
pub fn grab(_: &WebView, url: &str, from: &str, _: impl Fn() + 'static) {
    eprintln!("скачать {url} со страницы {from}");
}
pub fn on_focus(_: &WebView, _: impl Fn() + 'static) {}
pub fn on_page_menu(_: &WebView, _: impl Fn(Picked) + 'static) {}
pub fn alive(pid: u32) -> bool {
    Path::new("/proc").join(pid.to_string()).exists()
}
/// В проверках выбор делает переменная ISKRA_MENU: название пункта.
pub fn menu(_: &Window, items: &[MenuItem]) -> Option<u32> {
    fn find(items: &[MenuItem], name: &str) -> Option<u32> {
        items.iter().find_map(|i| match i {
            MenuItem::Item(id, text) if text == name => Some(*id),
            MenuItem::Sub(_, inner) => find(inner, name),
            _ => None,
        })
    }
    let name = std::fs::read_to_string(std::env::var_os("ISKRA_MENU")?).ok()?;
    find(items, name.trim())
}
/// Грубая замена: в Windows это делает движок.
pub fn force_dark(view: &WebView, _: bool, paint: bool) {
    let filter = if paint { "invert(.9) hue-rotate(180deg)" } else { "" };
    let _ = view.evaluate_script(&format!("document.documentElement.style.filter = '{filter}'"));
}
pub fn run_pressed(view: &WebView, script: &str) {
    let _ = view.evaluate_script(script);
}
pub fn on_zoom(_: &WebView, _: impl Fn(f64) + 'static) {}
pub fn on_audio(_: &WebView, _: impl Fn(bool) + 'static) {}
pub fn offer_passwords(_: &WebView, _: bool) {}
/// Сборка для Linux нужна только разработчику, настоящего шифрования здесь нет.
pub fn protect(bytes: &[u8]) -> Option<Vec<u8>> {
    Some(bytes.to_vec())
}
pub fn unprotect(bytes: &[u8]) -> Option<Vec<u8>> {
    Some(bytes.to_vec())
}
pub fn clip(_: &WebView, _: Option<(i32, i32, i32, i32)>) {}
/// GTK рисует детей в порядке добавления, поэтому переставляем страницу в конец.
pub fn raise(view: &WebView) {
    use gtk::prelude::*;
    use wry::WebViewExtUnix;
    let page = view.webview();
    let Some(fixed) = page.parent().and_then(|p| p.downcast::<gtk::Fixed>().ok()) else { return };
    if fixed.children().last().is_some_and(|last| *last == page) {
        return;
    }
    let (x, y) = (fixed.child_x(&page), fixed.child_y(&page));
    fixed.remove(&page);
    fixed.put(&page, x, y);
}
pub fn on_progress(_: &WebView, _: impl Fn(PathBuf, u64, u64) + 'static) {}
pub fn forget_download(_: &Path) {}
pub fn cancel_download(_: &Path) {}
pub fn on_crash(_: &WebView, _: impl Fn(Crash) + 'static) {}
pub fn is_playing(_: &WebView) -> bool {
    false
}
pub fn freeze(_: &WebView, _: impl FnOnce(bool) + 'static) {}
pub fn wake(_: &WebView) {}
pub fn set_low_memory(_: &WebView, _: bool) {}
pub fn frame_id(_: &WebView) -> u32 {
    0
}
pub fn processes(_: &WebView, done: impl FnOnce(Vec<Process>) + 'static) {
    let own = std::process::id();
    let list = crate::metrics::children(own);
    done(list.into_iter().filter(|p| *p != own).map(|pid| Process { pid, kind: "Движок", frames: vec![] }).collect());
}
pub fn watch_foreground(_: impl Fn() + 'static) {}
pub fn fullscreen_app(_: &Window) -> Fullscreen {
    Fullscreen::None
}
pub fn lower_priority(_: &WebView, _: bool) {}
pub fn claim_instance(_: &Path, _: &[String]) -> bool {
    true
}
pub fn listen(_: &Path, _: impl Fn(Vec<String>) + Send + 'static) {}
