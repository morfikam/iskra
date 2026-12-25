// Готовит страницу к показу в островке. Если есть видео, остаётся только оно и полоска прогресса,
// если играет музыка, появляется карточка трека. Вызов с false возвращает страницу как была.
(function mini(on) {
  const key = Symbol.for('iskra.mini');
  const player = document[Symbol.for('iskra.player')];
  const old = document[key];
  if (old && on && (!old.video || (old.video.isConnected && old.video === player?.video()))) return;
  if (old) {
    old.stop.abort(); clearInterval(old.timer);
    document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== old.sheet);
    old.video?.removeAttribute('data-iskra-video');
    old.host.remove();
    for (const el of old.parents) el.removeAttribute('data-iskra-up');
    delete document[key];
  }
  if (!on || !player) return;
  const video = player.video(), parents = [], stop = new AbortController();
  if (video) {
    for (let el = video.parentElement; el && el !== document.body; el = el.parentElement) { el.setAttribute('data-iskra-up', ''); parents.push(el); }
    video.setAttribute('data-iskra-video', '');
  }

  // Свои элементы живут в отдельном дереве: стили сайта на них не действуют.
  const host = document.createElement('div');
  host.setAttribute('data-iskra-host', '');
  const root = host.attachShadow({ mode: 'closed' }), own = new CSSStyleSheet();
  own.replaceSync(`
    * { box-sizing: border-box; margin: 0; }
    .bar { position: absolute; left: 0; right: 0; bottom: 0; height: 26px; cursor: pointer; pointer-events: auto; }
    .bar i { position: absolute; left: 14px; right: 14px; top: 12px; height: 3px; border-radius: 2px; background: #ffffff59; overflow: hidden; }
    .bar b { display: block; height: 100%; width: 0; background: #ff6b3d; }
    .card { position: absolute; inset: 0; background: #000; color: #fff; font: 14px/1.35 "Segoe UI Variable Text", "Segoe UI", Inter, system-ui, sans-serif; display: flex; gap: 16px; padding: 10px 16px 26px; pointer-events: auto; border-radius: 0 0 17px 17px; user-select: none; }
    img { width: 92px; height: 92px; border-radius: 10px; object-fit: cover; background: #1d1f22; flex: none; }
    .text { flex: 1; min-width: 0; display: flex; flex-direction: column; justify-content: center; }
    .text div { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .name { font-weight: 620; font-size: 15px; } .by { color: #ffffffa0; }
    .keys { display: flex; gap: 6px; margin: 8px 0 0 -8px; }
    button { width: 34px; height: 32px; border: 0; border-radius: 9px; background: none; color: #fff; cursor: pointer; display: grid; place-items: center; }
    button:hover { background: #ffffff24; } button[hidden], .bar[hidden], img[hidden] { display: none; }
    svg { width: 18px; height: 18px; fill: currentColor; }`);
  root.adoptedStyleSheets = [own];
  const make = (tag, cls, parent) => { const e = document.createElement(tag); if (cls) e.className = cls; parent.append(e); return e; };
  const icon = (button, path) => {
    const ns = 'http://www.w3.org/2000/svg', svg = document.createElementNS(ns, 'svg'), p = document.createElementNS(ns, 'path');
    svg.setAttribute('viewBox', '0 0 16 16'); p.setAttribute('d', path); svg.append(p); button.replaceChildren(svg);
  };

  let draw = () => {};
  if (!video) {
    const card = make('div', 'card', root), art = make('img', '', card), text = make('div', 'text', card);
    const name = make('div', 'name', text), by = make('div', 'by', text), keys = make('div', 'keys', text);
    const back = make('button', '', keys), play = make('button', '', keys), next = make('button', '', keys);
    icon(back, 'M3 3h2v10H3zM13 3v10L5.500 8z'); icon(next, 'M11 3h2v10h-2zM3 3v10l7.500-5z');
    back.onclick = () => player.back(); next.onclick = () => player.next(); play.onclick = () => { player.toggle(); setTimeout(draw, 150); };
    let shown, playing;
    draw = () => {
      const t = player.track();
      name.textContent = t.title || document.title; by.textContent = t.artist;
      if (shown !== t.art) { shown = t.art; art.hidden = !t.art; if (t.art) art.src = t.art; }
      back.hidden = !player.can('previoustrack'); next.hidden = !player.can('nexttrack');
      if (playing !== player.playing()) { playing = player.playing(); icon(play, playing ? 'M4 3h3v10H4zM9 3h3v10H9z' : 'M5 2.500l8 5.500-8 5.500z'); }
    };
  }
  const bar = make('div', 'bar', root), fill = make('b', '', make('i', '', bar));
  bar.onclick = (e) => {
    e.stopPropagation();
    const box = bar.getBoundingClientRect();
    player.seek(Math.min(1, Math.max(0, (e.clientX - box.left - 14) / (box.width - 28)))); tick();
  };
  const tick = () => {
    const at = player.position();
    bar.hidden = at === null; fill.style.width = (at ?? 0) * 100 + '%'; draw();
  };
  document.body.append(host);

  const sheet = new CSSStyleSheet();
  sheet.replaceSync(`
    html, body { overflow: hidden !important; scrollbar-width: none !important; background: #000 !important; }
    html::-webkit-scrollbar, body::-webkit-scrollbar, [data-iskra-up]::-webkit-scrollbar { display: none !important; }
    body *, body *::before, body *::after { visibility: hidden !important; }
    [data-iskra-up] { transform: none !important; translate: none !important; scale: none !important; rotate: none !important; filter: none !important;
      perspective: none !important; contain: none !important; content-visibility: visible !important; will-change: auto !important; container-type: normal !important;
      backdrop-filter: none !important; clip-path: none !important; mask: none !important; overflow: visible !important; opacity: 1 !important; z-index: auto !important; }
    [data-iskra-video] { visibility: visible !important; position: fixed !important; inset: 0 !important; width: 100vw !important; height: 100vh !important;
      min-width: 0 !important; min-height: 0 !important; max-width: none !important; max-height: none !important; margin: 0 !important; padding: 0 !important;
      transform: none !important; opacity: 1 !important; border: 0 !important; border-radius: 0 0 17px 17px !important;
      object-fit: contain !important; background: #000 !important; z-index: 2147483646 !important; }
    [data-iskra-host] { all: initial !important; visibility: visible !important; display: block !important; position: fixed !important; inset: 0 !important; z-index: 2147483647 !important; pointer-events: none !important; }`);
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  const again = () => { if (document[key] && player.video() !== video) mini(true); };
  document.addEventListener('playing', () => setTimeout(again, 60), { capture: true, signal: stop.signal });
  // Полоска обновляется раз в секунду и только пока островок на виду.
  const timer = setInterval(() => { if (!document.hidden) tick(); }, 1000);
  document[key] = { sheet, video, parents, host, stop, timer };
  tick();
})(__ON__);
