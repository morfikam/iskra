// Эквалайзер для плееров, встроенных в страницу: они живут в отдельных окошках,
// куда браузер напрямую не достаёт. Настройки приходят от главной страницы.
if (window.top !== window) (() => {
  // Боковые кнопки мыши над встроенным окошком листают всю страницу.
  for (const kind of ['mousedown', 'mouseup', 'auxclick']) window.addEventListener(kind, (e) => {
    if (!e.isTrusted || (e.button !== 3 && e.button !== 4)) return;
    e.preventDefault(); e.stopImmediatePropagation();
    if (kind === 'mouseup') e.button === 3 ? history.back() : history.forward();
  }, true);
__LIGHT__
__YOUTUBE__
  const known = new Set();
  const watch = (m) => { if (!known.has(m)) { known.add(m); m.addEventListener('playing', () => setTimeout(notice, 0)); } };
  document.addEventListener('playing', (e) => { if (e.target instanceof HTMLMediaElement) { watch(e.target); setTimeout(notice, 0); } }, true);
  HTMLMediaElement.prototype.play = new Proxy(HTMLMediaElement.prototype.play, { apply(f, self, args) { watch(self); ask(); return Reflect.apply(f, self, args); } });
__SOUND__
  const now = () => [...known].filter((m) => !m.paused && !m.ended)[0] || [...known].filter((m) => m.duration > 0).pop() || null;
  const position = () => { const m = now(); return m && isFinite(m.duration) && m.duration > 0 ? m.currentTime / m.duration : null; };
  const player = {
    all: () => [...known], buses, taken: (m) => taken.has(m), listen: (f) => { onSound = f; }, share() {}, inner: () => null, position, playing: () => [...known].some((m) => !m.paused && !m.ended),
    tell: (kind, text) => { try { window.top.postMessage({ iskra: 'info', info: JSON.parse(text) }, '*'); } catch {} },
  };
  const seek = (part) => { const m = now(); if (m && isFinite(m.duration)) m.currentTime = Math.min(1, Math.max(0, +part || 0)) * m.duration; };
  // Рекламным окошкам без звука эквалайзер не нужен, поэтому спрашиваем, только когда звук появился.
  let asked = false; const ask = () => { if (!asked) { asked = true; try { window.top.postMessage({ iskra: 'mix?' }, '*'); } catch {} } };
  onSound = ask;
  const KEY = Symbol.for('iskra.mixer');
  const load = () => {
    const own = Symbol.for('iskra.player');
    Object.defineProperty(document, own, { value: Object.freeze(player), configurable: true });
__MIXER__
    delete document[own];
  };
  window.addEventListener('message', (e) => {
    const d = e.data; if (e.source !== window.top || !d || !['mix', 'toggle', 'seek'].includes(d.iskra)) return;
    e.stopImmediatePropagation();
    if (d.iskra === 'toggle') { const m = now(); if (m) m.paused ? m.play() : m.pause(); return; }
    if (d.iskra === 'seek') return seek(d.part);
    if (!document[KEY]) { if (!d.mix || !(d.mix.on || d.watch)) return; load(); }
    document[KEY].set(d.mix, !!d.watch);
  }, true);
})();
