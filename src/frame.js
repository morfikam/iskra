// Эквалайзер для плееров, встроенных в страницу: они живут в отдельных окошках,
// куда браузер напрямую не достаёт. Настройки приходят от главной страницы.
if (window.top !== window) (() => {
  const known = new Set();
  const watch = (m) => { if (!known.has(m)) { known.add(m); m.addEventListener('playing', () => setTimeout(notice, 0)); } };
  document.addEventListener('playing', (e) => { if (e.target instanceof HTMLMediaElement) { watch(e.target); setTimeout(notice, 0); } }, true);
  HTMLMediaElement.prototype.play = new Proxy(HTMLMediaElement.prototype.play, { apply(f, self, args) { watch(self); ask(); return Reflect.apply(f, self, args); } });
__SOUND__
  const player = { all: () => [...known], buses, taken: (m) => taken.has(m), listen: (f) => { onSound = f; }, share() {}, tell() {}, position: () => null, playing: () => false };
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
    if (e.source !== window.top || !e.data || e.data.iskra !== 'mix') return;
    e.stopImmediatePropagation(); const mix = e.data.mix;
    if (!document[KEY]) { if (!mix || !mix.on) return; load(); }
    document[KEY].set(mix, false);
  }, true);
})();
