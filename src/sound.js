// Находит весь звук страницы: плееры и цепочки Web Audio. Общая часть inject.js и frame.js.
  // Многие сайты (SoundCloud, игры) сами обрабатывают звук. Перед выходом каждой такой цепочки
  // ставим прозрачный узел: в него эквалайзер и подключится, если его включат.
  const buses = new Map(), taken = new WeakSet();
  // Кто хочет знать о новом звуке: эквалайзер, когда он включён. Опрашивать страницу незачем.
  let onSound = null; const notice = () => { if (onSound) onSound(); };
  if (window.AudioNode && window.AudioContext) {
    const { connect, disconnect } = AudioNode.prototype;
    const isOut = (n) => n instanceof AudioDestinationNode && n.context instanceof AudioContext;
    const bus = (out) => {
      const c = out.context; let b = buses.get(c);
      if (!b) {
        for (const old of buses.keys()) if (old.state === 'closed') buses.delete(old);
        b = c.createGain(); connect.call(b, out); buses.set(c, b); setTimeout(notice, 0);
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
