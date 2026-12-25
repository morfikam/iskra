// Выполняется в каждой странице до её собственных скриптов.
// Ключ вкладки и ссылка на канал спрятаны в замыкании: сайт не может подделать команду.
(() => {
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
      else what = ctrl[e.code] || null;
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
  const mark = (now) => { if (now !== dirty) { dirty = now; send(now ? 'dirty' : 'clean'); } };
  window.addEventListener('input', (e) => {
    if (!e.isTrusted) return;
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

  // Видео в AV1 и VP9 старые видеокарты не умеют декодировать, и всю работу делает процессор.
  // Если движок сам говорит, что формат обойдётся дорого, скрываем его от сайта:
  // YouTube тогда отдаёт H.264, который видеокарта почти всегда берёт на себя.
  const caps = navigator.mediaCapabilities;
  if (__LIGHT_VIDEO__ && caps && window.MediaSource && MediaSource.isTypeSupported) {
    const costly = new Set();
    const family = (type) => /av01/.test(type) ? 'av01' : /vp0?9/.test(type) ? 'vp9' : null;
    const check = (name, contentType) => caps.decodingInfo({
      type: 'media-source',
      video: { contentType, width: 1920, height: 1080, bitrate: 4e6, framerate: 30 },
    }).then((r) => { if (r.supported && !r.powerEfficient) costly.add(name); }, () => {});
    // Если и H.264 идёт без видеокарты, замена ничего не даст.
    caps.decodingInfo({
      type: 'media-source',
      video: { contentType: 'video/mp4; codecs="avc1.640028"', width: 1920, height: 1080, bitrate: 6e6, framerate: 30 },
    }).then((r) => {
      if (!r.supported || !r.powerEfficient) return;
      check('av01', 'video/mp4; codecs="av01.0.08M.08"');
      check('vp9', 'video/webm; codecs="vp09.00.40.08"');
    }, () => {});
    MediaSource.isTypeSupported = new Proxy(MediaSource.isTypeSupported, {
      apply: (target, self, args) => !costly.has(family(String(args[0]))) && Reflect.apply(target, self, args),
    });
  }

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
  HTMLMediaElement.prototype.play = new Proxy(HTMLMediaElement.prototype.play, {
    apply(target, self, args) { watch(self); return Reflect.apply(target, self, args); },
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
  // Многие сайты (SoundCloud, игры) сами обрабатывают звук. Перед выходом каждой такой цепочки
  // ставим прозрачный узел: в него эквалайзер и подключится, если его включат.
  const buses = new Map(), taken = new WeakSet();
  if (window.AudioNode && window.AudioContext) {
    const { connect, disconnect } = AudioNode.prototype;
    const isOut = (n) => n instanceof AudioDestinationNode && n.context instanceof AudioContext;
    const bus = (out) => {
      const c = out.context; let b = buses.get(c);
      if (!b) {
        for (const old of buses.keys()) if (old.state === 'closed') buses.delete(old);
        b = c.createGain(); connect.call(b, out); buses.set(c, b);
      }
      return b;
    };
    AudioNode.prototype.connect = new Proxy(connect, { apply(f, self, args) {
      const out = args[0];
      if (!isOut(out) || self.context !== out.context) return Reflect.apply(f, self, args);
      Reflect.apply(f, self, [bus(out), ...args.slice(1)]); return out;
    } });
    AudioNode.prototype.disconnect = new Proxy(disconnect, { apply(f, self, args) {
      return Reflect.apply(f, self, isOut(args[0]) && buses.has(args[0].context) ? [buses.get(args[0].context), ...args.slice(1)] : args);
    } });
    const proto = AudioContext.prototype;
    proto.createMediaElementSource = new Proxy(proto.createMediaElementSource, { apply(f, self, args) { const n = Reflect.apply(f, self, args); taken.add(args[0]); return n; } });
    window.MediaElementAudioSourceNode = new Proxy(MediaElementAudioSourceNode, { construct(f, args, target) { const n = Reflect.construct(f, args, target); taken.add(args[1].mediaElement); return n; } });
    // Прямые пути к выходу, в обход узла сайта. Нужны самому эквалайзеру.
    buses.link = (from, to) => connect.call(from, to); buses.cut = (from) => disconnect.call(from);
  }

  Object.defineProperty(document, Symbol.for('iskra.player'), { value: Object.freeze({
    video: () => { const m = current(); return m && m.videoWidth > 0 && m.isConnected ? m : null; },
    all: () => [...known], buses, taken: (m) => taken.has(m),
    // Ответы на то, о чём спросил сам браузер. Команд среди них нет.
    tell: (kind, text) => { if (['mix', 'pick', 'files'].includes(kind)) send(kind + '=' + String(text).slice(0, 200000)); },
    track, playing: () => !!best(), can: (action) => typeof handlers[action] === 'function',
    next: () => act('nexttrack'), back: () => act('previoustrack'),
    toggle: () => {
      const m = current(), on = !!best();
      if (act(on ? 'pause' : 'play')) return;
      if (on) { for (const x of known) if (!x.paused) x.pause(); } else if (m) m.play();
    },
    position: () => { const m = current(); return m && isFinite(m.duration) && m.duration > 0 ? m.currentTime / m.duration : null; },
    seek: (part) => { const m = current(); if (!m || !isFinite(m.duration)) return; const at = part * m.duration; if (!act('seekto', { seekTime: at, fastSeek: false })) m.currentTime = at; },
  }) });

  // Щелчок внутри островка забирает клавиатуру. Браузер вернёт её странице, когда островок закроется.
  // Когда рядом открыты две страницы, щелчок делает свою текущей.
  document.addEventListener('pointerdown', (e) => { if (document[Symbol.for('iskra.mini')]) send('used'); else if (e.isTrusted) send('focus'); }, true);

  document.addEventListener('fullscreenchange', () => {
    send(document.fullscreenElement ? 'fullscreen' : 'windowed');
  }, true);

__PARTS__
})();
