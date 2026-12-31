// Переводит страницу на месте переводчиком, встроенным в движок: текст с компьютера не уходит.
// Второй запуск на той же странице возвращает оригинал.
(async () => {
  const TO = '__TO__', AUTO = __AUTO__, KEY = Symbol.for('iskra.translate');
  const player = document[Symbol.for('iskra.player')];
  const say = (state, percent) => player && player.tell('tr', JSON.stringify({ state, percent: percent || 0 }));
  const old = document[KEY];
  if (old) { if (old.busy || AUTO) return; delete document[KEY]; old.stop(); return say('off'); }
  if (typeof Translator === 'undefined') return say('none');
  const job = { busy: true, stop() {} };
  Object.defineProperty(document, KEY, { value: job, configurable: true });
  const quit = (state) => { delete document[KEY]; say(state); };

  // Движок без переводчика иногда не отвечает вовсе.
  const soon = (promise) => Promise.race([promise, new Promise((_, no) => setTimeout(() => no(new Error('silent')), 4000))]);

  const SKIP = 'script,style,noscript,code,pre,kbd,samp,textarea,svg,math,[translate=no],.notranslate,[contenteditable=""],[contenteditable=true]';
  const LETTERS = /\p{L}{2}/u, CYRILLIC = /[а-яёіїєґ]/i;
  const short = (code) => { const c = String(code || '').toLowerCase(); return /^zh.*(tw|hk|hant)/.test(c) ? 'zh-Hant' : c.split(/[-_]/)[0]; };
  const texts = (root) => {
    const list = [], ok = (n) => n.nodeType === 3 && LETTERS.test(n.data) && n.parentElement && !n.parentElement.closest(SKIP);
    if (root.nodeType === 3) return ok(root) ? [root] : list;
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) if (ok(walker.currentNode)) list.push(walker.currentNode);
    return list;
  };

  // С какого языка: спрашиваем движок, а если он не умеет, верим самой странице.
  const guess = async () => {
    const said = short(document.documentElement.lang);
    const sample = texts(document.body).map((n) => n.data.trim()).sort((a, b) => b.length - a.length).slice(0, 40).join(' ').slice(0, 3000);
    try {
      if (typeof LanguageDetector !== 'undefined' && (!said || await soon(LanguageDetector.availability()) === 'available')) {
        const detector = await soon(LanguageDetector.create()), [best] = await soon(detector.detect(sample));
        detector.destroy && detector.destroy();
        if (best && best.confidence > .5 && best.detectedLanguage !== 'und') return short(best.detectedLanguage);
      }
    } catch {}
    return said || (CYRILLIC.test(sample) ? 'ru' : 'en');
  };

  let from, translator;
  try {
    from = await guess();
    if (from === TO) return quit('same');
    const pair = { sourceLanguage: from, targetLanguage: TO }, state = await soon(Translator.availability(pair));
    if (state === 'unavailable') return quit('none');
    if (state !== 'available') { if (AUTO) return quit('off'); say('load'); }
    // Если загрузка словаря не двигается, не заставляем ждать вечно.
    let alive = Date.now(), dog;
    const stuck = new Promise((_, no) => { dog = setInterval(() => { if (Date.now() - alive > 25000) no(new Error('stuck')); }, 1000); });
    try {
      translator = await Promise.race([stuck, Translator.create({ ...pair, monitor: (m) => m.addEventListener('downloadprogress', (e) => {
        const now = Math.round((e.total ? e.loaded / e.total : e.loaded) * 100); alive = Date.now(); if (now > 0 && now < 100) say('load', now);
      }) })]);
    } finally { clearInterval(dog); }
  } catch (e) { return quit(e && e.name === 'NotAllowedError' ? 'again' : 'none'); }

  const known = new Map(), done = new Map(), waiting = new Map(), queue = [];
  let running = 0, stopped = false, first = true, failed = 0;
  const one = async (node) => {
    const source = node.data, [, left, body, right] = /^(\s*)([\s\S]*?)(\s*)$/.exec(source);
    const key = body.replace(/\s+/g, ' ');
    try {
      if (!known.has(key)) { if (known.size > 5000) known.clear(); known.set(key, translator.translate(key)); }
      const result = await known.get(key); failed = 0;
      if (stopped || node.data !== source) return;
      done.set(node, { source, result: left + result + right });
      node.data = left + result + right;
    } catch { known.delete(key); failed++; }
    if (first) { first = false; say(failed ? 'fail' : 'done'); }
  };
  const pump = () => { while (!stopped && running < 4 && queue.length && failed < 20) { running++; one(queue.shift()).finally(() => { running--; pump(); }); } };
  // Переводим только то, что видно или вот-вот появится: длинная страница не грузит процессор целиком.
  const near = new IntersectionObserver((list) => {
    for (const e of list) if (e.isIntersecting) { near.unobserve(e.target); const nodes = waiting.get(e.target); waiting.delete(e.target); if (nodes) queue.push(...nodes); }
    pump();
  }, { rootMargin: '800px 0px' });
  const take = (root) => {
    for (const node of texts(root)) {
      const was = done.get(node); if (was && was.result === node.data) continue;
      // Уже на нужном языке: русские комментарии под английской статьёй не трогаем.
      if (/^(ru|uk)$/.test(TO) && !/^(ru|uk|be|bg|sr|mk)$/.test(from) && CYRILLIC.test(node.data)) continue;
      const box = node.parentElement;
      if (/^(OPTION|TITLE)$/.test(box.tagName)) { queue.push(node); continue; }
      if (!waiting.has(box)) waiting.set(box, new Set());
      waiting.get(box).add(node); near.observe(box);
    }
    pump();
  };
  const watch = new MutationObserver((list) => {
    for (const m of list) if (m.type === 'characterData') take(m.target); else for (const n of m.addedNodes) if (n.nodeType === 1 || n.nodeType === 3) take(n);
    if (done.size > 3000) for (const n of done.keys()) if (!n.isConnected) done.delete(n);
  });
  job.stop = () => {
    stopped = true; watch.disconnect(); near.disconnect(); queue.length = 0;
    for (const [node, t] of done) if (node.data === t.result) node.data = t.source;
    done.clear(); translator.destroy && translator.destroy();
  };
  job.busy = false;
  watch.observe(document.body, { childList: true, subtree: true, characterData: true });
  take(document.body);
})();
