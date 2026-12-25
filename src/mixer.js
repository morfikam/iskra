// Эквалайзер вкладки: басы, середина, верха, громкость, фильтр, эффекты и сэмплы.
// Звук плеера идёт через Web Audio самой страницы: в своей цепочке или на выходе цепочки сайта. Пока пользователь его не включил, скрипта на странице нет.
(() => {
  const KEY = Symbol.for('iskra.mixer'), player = document[Symbol.for('iskra.player')];
  if (document[KEY] || !player) return;
  let own = null, state = { on: false }, timer = 0, trouble = '';
  const sources = new Set(), rigs = new Map();
  const clamp = (v, a, b) => Math.min(b, Math.max(a, +v || 0));
  // Чужой звук без разрешения сайта Web Audio отдаёт тишиной. Поэтому обычный файл сначала
  // пробуем открыть рядом, с просьбой о разрешении, и только потом забираем плеер.
  // Ответ: take можно брать, reload взять можно после повторного открытия, no нельзя.
  const verdicts = new WeakMap(), address = (m) => m.currentSrc || m.src;
  const judge = (m) => {
    const url = address(m), old = verdicts.get(m);
    if (old && old.url === url) return old.answer;
    const remember = (answer) => { verdicts.set(m, { url, answer }); return answer; };
    if (!/^https?:/.test(url) || m.crossOrigin !== null) return remember('take');
    const same = new URL(url).origin === location.origin;
    return remember(new Promise((done) => {
      const probe = document.createElement(m.tagName === 'VIDEO' ? 'video' : 'audio'), end = (answer) => { clearTimeout(wait); probe.onloadedmetadata = probe.onerror = null; probe.removeAttribute('src'); probe.load(); remember(answer); done(answer); };
      const wait = setTimeout(() => end('no'), 8000);
      probe.crossOrigin = 'anonymous'; probe.preload = 'metadata'; probe.muted = true;
      probe.onloadedmetadata = () => end(same ? 'take' : 'reload'); probe.onerror = () => end('no'); probe.src = url;
    }));
  };
  // Открываем тот же файл заново, на том же месте.
  const reload = (m) => new Promise((done) => {
    const url = address(m), at = m.currentTime, rate = m.playbackRate, endless = !isFinite(m.duration);
    m.addEventListener('loadedmetadata', () => { if (!endless) m.currentTime = at; m.playbackRate = rate; m.play().catch(() => {}); done(); }, { once: true });
    setTimeout(done, 8000); m.crossOrigin = 'anonymous'; m.src = url; m.load();
  });

  // Один набор ручек на каждый AudioContext: узлы разных контекстов соединять нельзя.
  const rig = (ctx) => {
  const glide = (param, value) => param.setTargetAtTime(value, ctx.currentTime, 0.02);
  const node = (type, set) => { const n = ctx[type](); for (const k in set) if (n[k] instanceof AudioParam) n[k].value = set[k]; else n[k] = set[k]; return n; };
  const effects = {
    // x: скорость, y: глубина.
    slicer: () => {
      const gate = node('createGain'), wave = node('createOscillator', { type: 'square', frequency: 8 }), depth = node('createGain', { gain: 0.5 }), soft = node('createBiquadFilter', { type: 'lowpass', frequency: 150 });
      wave.connect(soft).connect(depth).connect(gate.gain); wave.start();
      return { input: gate, output: gate, dry: 0, set: (x, y) => { glide(wave.frequency, 2 * 8 ** x); glide(depth.gain, y / 2); glide(gate.gain, 1 - y / 2); }, stop: () => wave.stop() };
    },
    // x: пауза между повторами, y: сколько повторов.
    echo: () => {
      const line = ctx.createDelay(1), back = node('createGain'), out = node('createGain');
      line.connect(back).connect(line); line.connect(out);
      return { input: line, output: out, dry: 1, set: (x, y) => { glide(line.delayTime, 0.08 + x * 0.6); glide(back.gain, y * 0.85); glide(out.gain, 0.4 + y * 0.6); }, stop() {} };
    },
    flanger: () => {
      const line = ctx.createDelay(0.05), wave = node('createOscillator', { frequency: 0.3 }), depth = node('createGain', { gain: 0.0035 }), back = node('createGain', { gain: 0.4 }), out = node('createGain');
      line.delayTime.value = 0.005; wave.connect(depth).connect(line.delayTime); line.connect(back).connect(line); line.connect(out); wave.start();
      return { input: line, output: out, dry: 0.7, set: (x, y) => { glide(wave.frequency, 0.08 * 50 ** x); glide(back.gain, y * 0.88); glide(out.gain, 0.5 + y * 0.5); }, stop: () => wave.stop() };
    },
    // x: яркость, y: сила.
    reverb: () => {
      const length = Math.round(ctx.sampleRate * 2.6), hall = ctx.createBuffer(2, length, ctx.sampleRate);
      for (let c = 0; c < 2; c++) { const d = hall.getChannelData(c); for (let i = 0; i < length; i++) d[i] = (Math.random() * 2 - 1) * (1 - i / length) ** 3; }
      const room = node('createConvolver', { buffer: hall }), tone = node('createBiquadFilter', { type: 'lowpass' }), out = node('createGain');
      room.connect(tone).connect(out);
      return { input: room, output: out, dry: 1, set: (x, y) => { glide(tone.frequency, 600 * 20 ** x); glide(out.gain, y * 3); }, stop() {} };
    },
  };

  const curve = (fn) => Float32Array.from({ length: 2049 }, (_, i) => fn(i / 1024 - 1));
  // Срез 24 дБ на октаву: два одинаковых фильтра подряд.
  const cut = (type, frequency) => { const a = node('createBiquadFilter', { type, frequency, Q: -3.01 }), b = node('createBiquadFilter', { type, frequency, Q: -3.01 }); a.connect(b); return [a, b]; };
  const chain = (() => {
    const input = node('createGain'), body = node('createGain'), direct = node('createGain'), meter = node('createAnalyser', { fftSize: 1024 }), sum = node('createGain');
    // Три полосы, как на диджейском пульте: каждую можно и поднять, и убрать совсем.
    const [l1, l2] = cut('lowpass', 180), [h1, h2] = cut('highpass', 180), [m1, m2] = cut('lowpass', 3200), [t1, t2] = cut('highpass', 3200);
    const even = node('createBiquadFilter', { type: 'allpass', frequency: 3200, Q: Math.SQRT1_2 });
    const bass = node('createGain'), mid = node('createGain'), high = node('createGain'), kick = node('createBiquadFilter', { type: 'peaking', frequency: 58, Q: 0.8 });
    input.connect(body); body.connect(l1); body.connect(h1); h2.connect(m1); h2.connect(t1);
    // Поднятый бас сжимаем отдельно: гудит плотно, но голос под каждый удар не проваливается.
    const press = node('createDynamicsCompressor', { threshold: 0, knee: 6, ratio: 5, attack: 0.012, release: 0.12 });
    l2.connect(even).connect(kick).connect(bass).connect(press).connect(sum); m2.connect(mid).connect(sum); t2.connect(high).connect(sum);
    // Обертоны баса: по ним его слышно даже в маленьких колонках и наушниках.
    const grit = node('createWaveShaper', { curve: curve((x) => Math.tanh(4 * x) + 0.35 * x * x), oversample: '2x' }), [g1, g2] = cut('highpass', 95), g3 = node('createBiquadFilter', { type: 'lowpass', frequency: 420 }), warm = node('createGain', { gain: 0 });
    bass.connect(grit).connect(g1); g2.connect(g3).connect(warm).connect(sum);
    // Фильтр тоже 24 дБ и с лёгким «свистом» на срезе.
    const low = [0, 1].map(() => node('createBiquadFilter', { type: 'lowpass', frequency: 21000, Q: -3.01 })), up = [0, 1].map(() => node('createBiquadFilter', { type: 'highpass', frequency: 10, Q: -3.01 }));
    const dry = node('createGain'), wet = node('createGain', { gain: 0 }), gain = node('createGain'), fader = node('createGain'), last = up[1];
    sum.connect(low[0]).connect(low[1]).connect(up[0]).connect(up[1]).connect(dry).connect(gain); wet.connect(gain);
    // На выходе быстрый ограничитель и мягкий потолок: громко, но без треска.
    const limit = node('createDynamicsCompressor', { threshold: 0, knee: 0, ratio: 3, attack: 0.002, release: 0.08 });
    // Кривая рассчитана на сигнал втрое выше потолка, поэтому на входе делим на три.
    const trim = node('createGain', { gain: 1 / 3 }), roof = node('createWaveShaper', { curve: curve((x) => { const a = Math.abs(3 * x); return Math.sign(x) * (a < 0.75 ? a : 0.75 + 0.23 * Math.tanh((a - 0.75) / 0.23)); }) });
    gain.connect(fader).connect(limit).connect(trim).connect(roof).connect(meter);
    // Выключенный пульт и пульт в нулевом положении звук не трогают совсем: он идёт в обход.
    input.connect(direct).connect(meter); player.buses.link(meter, ctx.destination);
    return { input, body, direct, bass, kick, press, warm, mid, high, low, up, last, dry, wet, gain, fader, limit, meter, fx: null, name: '' };
  })();

  const apply = () => {
    const c = chain, s = state, on = !!s.on && (!!s.fxOn || s.volume !== 1 || ['bass', 'mid', 'high', 'gain', 'filter'].some((k) => s[k]));
    const db = (v, top) => (v <= -39 ? 0 : 10 ** (clamp(v, -40, top) / 20)), b = clamp(s.bass, -40, 24), push = Math.max(0, b) / 24;
    glide(c.body.gain, on ? 1 : 0); glide(c.direct.gain, on ? 0 : 1);
    // Музыка уже записана почти на максимуме. Чтобы басу было куда расти, остальное чуть отступает.
    const room = 10 ** (-3 * push / 20);
    glide(c.bass.gain, db(b * 0.6, 24)); glide(c.kick.gain, 10 * push); glide(c.press.threshold, -8 * push); glide(c.warm.gain, 0.3 * push ** 1.5);
    glide(c.mid.gain, db(s.mid, 18) * room); glide(c.high.gain, db(s.high, 18) * room);
    glide(c.gain.gain, 10 ** (clamp(s.gain, -20, 20) / 20)); glide(c.fader.gain, clamp(s.volume, 0, 1));
    const f = clamp(s.filter, -1, 1), q = Math.abs(f) < 0.02 ? -3.01 : -3.01 + 7 * Math.min(1, Math.abs(f) * 3);
    for (const [i, n] of c.low.entries()) { glide(n.frequency, f < -0.02 ? 20000 * 0.005 ** -f : 21000); glide(n.Q, i && f < 0 ? q : -3.01); }
    for (const [i, n] of c.up.entries()) { glide(n.frequency, f > 0.02 ? 20 * 400 ** f : 10); glide(n.Q, i && f > 0 ? q : -3.01); }
    const name = on && s.fxOn && effects[s.fx] ? s.fx : '';
    if (name !== c.name) {
      const old = c.fx;
      if (old) setTimeout(() => { c.last.disconnect(old.input); old.output.disconnect(); old.stop(); }, 120);
      c.name = name; c.fx = name ? effects[name]() : null;
      if (c.fx) { c.last.connect(c.fx.input); c.fx.output.connect(c.wet); }
      if (c.fx || !old) { glide(c.dry.gain, c.fx ? c.fx.dry : 1); glide(c.wet.gain, c.fx ? 1 : 0); } else { glide(c.dry.gain, 1); glide(c.wet.gain, 0); }
    }
    if (c.fx) c.fx.set(clamp(s.x, 0, 1), clamp(s.y, 0, 1));
  };

  // Сэмплы не записаны, а собраны из шума и генераторов.
  const hit = (type, from, to, time, loud = 0.5, shape = 'sine') => {
    const t = ctx.currentTime, out = node('createGain', { gain: loud }); let s;
    if (type === 'noise') {
      const b = ctx.createBuffer(1, Math.ceil(ctx.sampleRate * time), ctx.sampleRate), d = b.getChannelData(0); for (let i = 0; i < d.length; i++) d[i] = Math.random() * 2 - 1;
      s = node('createBufferSource', { buffer: b }); const f = node('createBiquadFilter', { type: 'bandpass', Q: 0.8 }); f.frequency.setValueAtTime(from, t); f.frequency.exponentialRampToValueAtTime(to, t + time); s.connect(f).connect(out);
    } else { s = node('createOscillator', { type: shape }); s.frequency.setValueAtTime(from, t); s.frequency.exponentialRampToValueAtTime(to, t + time); s.connect(out); }
    out.gain.setValueAtTime(loud, t); out.gain.exponentialRampToValueAtTime(0.001, t + time); out.connect(chain.limit); s.start(t); s.stop(t + time);
  };
  const horn = (time) => { for (const f of [466, 470, 588, 698]) hit('tone', f, f * 0.97, time, 0.14, 'sawtooth'); };
  const pads = [
    () => { horn(0.16); setTimeout(() => horn(0.16), 170); setTimeout(() => horn(0.9), 340); },
    () => hit('tone', 160, 38, 0.5, 1),
    () => { for (const d of [0, 12, 26]) setTimeout(() => hit('noise', 1500, 1200, 0.14, 0.9), d); },
    () => { hit('noise', 3000, 1800, 0.2, 0.7); hit('tone', 220, 140, 0.12, 0.5, 'triangle'); },
    () => hit('noise', 9500, 9000, 0.07, 0.8),
    () => hit('tone', 2400, 90, 0.45, 0.25, 'sawtooth'),
    () => { for (let i = 0; i < 3; i++) setTimeout(() => { hit('tone', 500, 1250, 0.32, 0.22, 'triangle'); }, i * 330); },
    () => { hit('noise', 500, 5200, 0.13, 1); setTimeout(() => hit('noise', 4200, 420, 0.17, 1), 130); },
  ];

  const samples = new Float32Array(1024);
  const level = () => { let top = 0; chain.meter.getFloatTimeDomainData(samples); for (const v of samples) top = Math.max(top, Math.abs(v)); return top; };
  return { ctx, input: chain.input, apply, level, pad: (n) => pads[n]() };
  };

  // Плеер, которым сайт распоряжается сам, слышно на выходе цепочки сайта. Остальные забираем в свою.
  const loose = () => player.all().filter((m) => !sources.has(m) && !player.taken(m) && !m.srcObject && !m.paused);
  const live = () => [...rigs.values()].filter((r) => r.ctx.state === 'running');
  const wake = async () => {
    own ||= new AudioContext();
    if (own.state !== 'running') await Promise.race([own.resume(), new Promise((r) => setTimeout(r, 400))]);
    // Без щелчка по странице браузер звук не разрешает: тогда ждём его и плеер пока не забираем.
    if (own.state !== 'running') return false;
    if (!rigs.has(own)) rigs.set(own, rig(own));
    return true;
  };
  const busy = new WeakSet();
  const start = async () => {
    for (const c of rigs.keys()) if (c.state === 'closed') rigs.delete(c);
    for (const [c, bus] of player.buses) if (!rigs.has(c) && c.state !== 'closed') {
      const r = rig(c); rigs.set(c, r); player.buses.cut(bus); player.buses.link(bus, r.input);
    }
    for (const r of rigs.values()) r.apply();
    // Выключенному или ровному пульту чужие плееры не нужны.
    if (!state.on) return;
    let now = '';
    for (const m of loose()) {
      if (busy.has(m)) continue;
      busy.add(m);
      try {
        const answer = await judge(m);
        if (answer === 'no') { now = 'foreign'; continue; }
        if (!(await wake())) { now = 'click'; continue; }
        if (answer === 'reload') await reload(m);
        if (!sources.has(m) && !player.taken(m)) { player.buses.link(own.createMediaElementSource(m), rigs.get(own).input); sources.add(m); }
      } catch { now = 'busy'; } finally { busy.delete(m); }
    }
    trouble = now;
    for (const r of rigs.values()) r.apply();
  };
  document.addEventListener('pointerup', () => { if (state.on && trouble === 'click') start(); }, true);

  let quiet = 0;
  const report = () => {
    if (state.on) start();
    const loud = Math.max(0, ...live().map((r) => r.level()));
    const sounding = player.all().some((m) => (sources.has(m) || player.taken(m)) && !m.paused && !m.muted && m.volume > 0 && m.readyState > 2);
    quiet = state.on && sounding && loud < 1e-5 && state.volume > 0 ? quiet + 1 : 0;
    // Сайт перенаправил плеер на чужой адрес: понять это можно только по тишине.
    const at = player.position(), inner = player.inner();
    // Играет встроенный плеер: показываем то, что сообщил он.
    const say = inner ? { level: +inner.level || 0, at: Number.isFinite(inner.at) ? inner.at : -1, playing: !!inner.playing, trouble: String(inner.trouble || '').slice(0, 20) } : { level: +loud.toFixed(3), at: at === null ? -1 : +at.toFixed(4), playing: player.playing(), trouble: quiet > 16 ? 'silent' : trouble };
    player.tell('mix', JSON.stringify(say));
  };

  Object.defineProperty(document, KEY, { value: Object.freeze({
    set: (next, watch) => {
      state = next; player.share(next, !!watch);
      player.listen(state.on || rigs.size ? start : null);
      if (state.on || rigs.size) start();
      // Показания нужны, только пока эквалайзер открыт.
      clearInterval(timer); timer = watch ? setInterval(report, 250) : 0;
    },
    pad: async (n) => { if (n < 8 && !live().length) await wake(); const r = live()[0]; if (n < 8 && r) { r.apply(); r.pad(n); } },
  }) });
})();
