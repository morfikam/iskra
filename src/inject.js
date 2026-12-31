// Выполняется в каждой странице до её собственных скриптов.
// Ключ вкладки и ссылка на канал спрятаны в замыкании: сайт не может подделать команду.
// Во встроенных окошках работает frame.js: на Windows движок запускает этот файл и там.
if (window.top === window) (() => {
  const w = window.chrome && window.chrome.webview;
  const g = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.ipc;
  const channel = w || g;
  if (!channel) return;
  const post = channel.postMessage.bind(channel);
  const send = (what) => post('__TOKEN__' + what);
  const stop = Event.prototype.preventDefault;
  const call = Function.prototype.call.bind(Function.prototype.call);

  // code, а не key: сочетания работают и в русской, и в украинской раскладке.
  const ctrl = { KeyT: 'new', KeyW: 'close', KeyL: 'address', KeyD: 'bookmark', KeyH: 'history', KeyB: 'bookmarks', KeyK: 'ai', KeyJ: 'downloads', KeyE: 'commands' };
  const shifted = { KeyT: 'reopen', KeyN: 'private' };
  window.addEventListener('keydown', (e) => {
    if (!e.isTrusted) return;
    let what = null;
    if (e.ctrlKey && !e.altKey) {
      if (e.code === 'Tab') what = e.shiftKey ? 'prev' : 'next';
      else if (e.shiftKey) what = shifted[e.code] || null;
      else if (/^Digit[1-9]$/.test(e.code)) what = 'tab' + e.code[5];
      else what = /^(Digit|Numpad)0$/.test(e.code) ? 'zoom0' : ctrl[e.code] || null;
    } else if (e.altKey && !e.ctrlKey && !e.shiftKey) {
      if (e.code === 'ArrowLeft') what = 'back';
      if (e.code === 'ArrowRight') what = 'forward';
    } else if (e.code === 'F6') what = 'address';
    else if (e.shiftKey && e.code === 'Escape') what = 'tasks';
    else if (e.code === 'F8') what = 'split';
    else if (e.code === 'F9') what = 'reader';
    if (what) { call(stop, e); if (!e.repeat || what === 'next' || what === 'prev') send(what); }
  }, true);

  // Боковые кнопки мыши: назад и вперёд.
  for (const kind of ['mousedown', 'mouseup', 'auxclick']) window.addEventListener(kind, (e) => {
    if (!e.isTrusted || (e.button !== 3 && e.button !== 4)) return;
    call(stop, e); e.stopImmediatePropagation();
    if (kind === 'mouseup') send(e.button === 3 ? 'back' : 'forward');
  }, true);

  // Вкладку с недописанным текстом выгружать нельзя. Уточняем, когда её прячут:
  // если поле уже пустое (сообщение отправлено), защита снимается.
  const touched = new Set();
  let dirty = false;
  // Ползунки, галочки и строка поиска не черновик: из-за них вкладка держала бы память вечно.
  const draft = (el) => !(el instanceof Element) || !(el.matches('select, input:is([type=range], [type=checkbox], [type=radio], [type=color], [type=search]), [role=searchbox], [name=q], [name=query], [name=search], [name=keyword], [name=search_query]') || el.closest('[role=search]'));
  const mark = (now) => { if (now !== dirty) { dirty = now; send(now ? 'dirty' : 'clean'); } };
  window.addEventListener('input', (e) => {
    if (!e.isTrusted || !draft(e.composedPath()[0])) return;
    if (touched.size < 50) touched.add(e.composedPath()[0]);
    mark(true);
  }, true);
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden || !dirty) return;
    for (const el of touched) if (!el.isConnected || !String(el.value ?? el.textContent ?? '').trim()) touched.delete(el);
    mark(touched.size > 0);
  }, true);

  // Звонок узнаём по доступу к микрофону или камере.
  const media = navigator.mediaDevices;
  if (media && media.getUserMedia) {
    media.getUserMedia = new Proxy(media.getUserMedia, {
      apply(target, self, args) {
        const result = Reflect.apply(target, self, args);
        result.then(() => send('call'), () => {});
        return result;
      },
    });
  }

__LIGHT__

  // Что играет на странице: видео, музыка (в том числе плеером, которого нет в разметке) или трансляция.
  const known = new Set(), handlers = {};
  const isMedia = (m) => m instanceof HTMLMediaElement;
  const live = (m) => !!m.srcObject && m.videoWidth > 200;
  const audible = (m) => isMedia(m) && !m.paused && !m.ended && (live(m) || (!m.muted && m.volume > 0 && !(m.duration < 5)));
  const size = (m) => m.videoWidth * m.videoHeight;
  // Самое крупное: на звонке это демонстрация экрана, а не камера.
  const best = () => [...known].filter(audible).sort((a, b) => size(b) - size(a))[0] || null;
  let said = null, lastOne = null;
  const tell = (what) => { if (what !== said) { said = what; send(what); } };
  // Где сейчас трек: сообщаем, только когда место или длина изменились не сами по себе.
  let began = 0, length = 0;
  const clock = (m) => {
    const d = isFinite(m.duration) ? m.duration : 0, at = Date.now() / 1000 - m.currentTime / (m.playbackRate || 1);
    if (Math.abs(at - began) > 2 || Math.abs(d - length) > 1) { began = at; length = d; send('time=' + JSON.stringify([m.currentTime, d])); }
  };
  const look = () => {
    for (const m of known) if (!m.isConnected && m.paused && known.size > 20) known.delete(m);
    const m = best();
    if (!m) return tell('pause');
    lastOne = m; clock(m);
    tell(m.videoWidth > 0 && m.isConnected ? (live(m) ? 'live' : 'video') + (m.videoWidth / m.videoHeight).toFixed(3) : 'play');
  };
  const signals = ['playing', 'pause', 'ended', 'emptied', 'volumechange', 'resize', 'seeked', 'durationchange'];
  const watch = (m) => {
    if (!isMedia(m) || known.has(m)) return;
    known.add(m);
    for (const name of signals) m.addEventListener(name, () => setTimeout(look, 0));
  };
  for (const name of signals) document.addEventListener(name, (e) => { watch(e.target); setTimeout(look, 0); }, true);
  document.addEventListener('playing', () => setTimeout(notice, 0), true);
  HTMLMediaElement.prototype.play = new Proxy(HTMLMediaElement.prototype.play, {
    apply(target, self, args) { if (!known.has(self)) { watch(self); self.addEventListener('playing', () => setTimeout(notice, 0)); } return Reflect.apply(target, self, args); },
  });

  // Название трека, обложку и кнопки «назад» и «вперёд» сайты сообщают через Media Session.
  const session = navigator.mediaSession;
  const track = () => {
    const t = session && session.metadata, art = t && [...t.artwork].map((a) => a.src).pop();
    return { title: String((t && t.title) || '').slice(0, 200), artist: String((t && t.artist) || '').slice(0, 200), art: String(art || '') };
  };
  if (session) {
    const proto = MediaSession.prototype, meta = Object.getOwnPropertyDescriptor(proto, 'metadata');
    proto.setActionHandler = new Proxy(proto.setActionHandler, {
      apply(target, self, args) { handlers[args[0]] = args[1]; return Reflect.apply(target, self, args); },
    });
    if (meta && meta.set) Object.defineProperty(proto, 'metadata', { ...meta, set(value) { meta.set.call(this, value); const t = track(); if (!/^https?:/.test(t.art) || t.art.length > 1000) t.art = ''; send('track' + JSON.stringify(t)); } });
  }
  const act = (action, more) => { const f = handlers[action]; if (typeof f === 'function') { f({ action, ...more }); return true; } return false; };
  const current = () => best() || (lastOne && known.has(lastOne) ? lastOne : null);
__SOUND__
  // Плеер внутри чужого окошка на странице спрашивает настройки эквалайзера у нас и сообщает, что у него играет.
  const frames = new Map(); let shared = null;
  const pass = (to, what) => { try { to.postMessage(what, '*'); } catch { frames.delete(to); } };
  window.addEventListener('message', (e) => {
    const d = e.data; if (!d || !e.source || (d.iskra !== 'mix?' && d.iskra !== 'info')) return;
    e.stopImmediatePropagation();
    if (d.iskra === 'info') { if (frames.has(e.source)) frames.set(e.source, { ...d.info, seen: Date.now() }); return; }
    frames.set(e.source, null); if (shared) pass(e.source, shared);
  }, true);
  // Окошко, в котором сейчас звук, или последнее, где он был.
  const inner = () => { const all = [...frames].filter(([w, i]) => !w.closed && i && Date.now() - i.seen < 3000); return all.find(([, i]) => i.playing) || all[0]; };

  Object.defineProperty(document, Symbol.for('iskra.player'), { value: Object.freeze({
    video: () => { const m = current(); return m && m.videoWidth > 0 && m.isConnected ? m : null; },
    all: () => [...known], buses, taken: (m) => taken.has(m), listen: (f) => { onSound = f; },
    share: (mix, watch) => { shared = { iskra: 'mix', mix, watch }; for (const w of [...frames.keys()]) if (w.closed) frames.delete(w); else pass(w, shared); },
    inner: () => { const f = best() ? null : inner(); return f ? f[1] : null; },
    // Ответы на то, о чём спросил сам браузер. Команд среди них нет.
    tell: (kind, text) => { if (['mix', 'pick', 'files', 'tr'].includes(kind)) send(kind + '=' + String(text).slice(0, 200000)); },
    track, playing: () => !!best(), can: (action) => typeof handlers[action] === 'function',
    next: () => act('nexttrack'), back: () => act('previoustrack'),
    toggle: () => {
      const f = !best() && inner(); if (f) return pass(f[0], { iskra: 'toggle' });
      const m = current(), on = !!best();
      if (act(on ? 'pause' : 'play')) return;
      if (on) { for (const x of known) if (!x.paused) x.pause(); } else if (m) m.play();
    },
    position: () => { const m = current(); return m && isFinite(m.duration) && m.duration > 0 ? m.currentTime / m.duration : null; },
    seek: (part) => { const f = !best() && inner(); if (f) return pass(f[0], { iskra: 'seek', part }); const m = current(); if (!m || !isFinite(m.duration)) return; const at = part * m.duration; if (!act('seekto', { seekTime: at, fastSeek: false })) m.currentTime = at; },
  }) });

  // Щелчок внутри островка забирает клавиатуру. Браузер вернёт её странице, когда островок закроется.
  // Когда рядом открыты две страницы, щелчок делает свою текущей.
  document.addEventListener('pointerdown', (e) => { if (document[Symbol.for('iskra.mini')]) send('used'); else if (e.isTrusted) send('focus'); }, true);

  document.addEventListener('fullscreenchange', () => {
    send(document.fullscreenElement ? 'fullscreen' : 'windowed');
  }, true);

__PARTS__
})();
