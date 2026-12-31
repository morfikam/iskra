// Тёмный вид. Светлые страницы перекрашивает движок, а этот скрипт исправляет его промахи:
// сообщает, что сайт уже тёмный сам, и чинит блоки, где светлый текст попал на светлый фон.
if (/^https?:$/.test(location.protocol)) (() => {
  // Движок затемняет фон ярче 205 и осветляет текст темнее 150. Всё, что между ними, остаётся как было.
  const LIGHT = 212, INK = 150, MID = 128;
  const read = (text) => { const m = /^rgba?\(([\d.]+), ([\d.]+), ([\d.]+)(?:, ([\d.]+))?\)/.exec(text); return m && { r: +m[1], g: +m[2], b: +m[3], a: m[4] === undefined ? 1 : +m[4] }; };
  const shine = (c) => (c.r * 299 + c.g * 587 + c.b * 114) / 1000;
  const stops = (image) => (image.match(/rgba?\([^)]*\)/g) || []).map(read).filter((c) => c && c.a > .5);
  const picture = (image) => image.includes('url(');

  // Тёмная ли страница сама по себе. Движок меняет цвета только при рисовании, стили остаются исходными.
  const under = (x, y) => {
    for (let el = document.elementFromPoint(x, y); el; el = el.parentElement) {
      const s = getComputedStyle(el), c = read(s.backgroundColor);
      if (/^(IMG|VIDEO|CANVAS|IFRAME)$/.test(el.tagName)) return null;
      if (picture(s.backgroundImage)) return null;
      const g = stops(s.backgroundImage);
      if (g.length) return g.reduce((sum, c) => sum + shine(c), 0) / g.length;
      if (c && c.a > .5) return shine(c);
    }
    // Ниже содержимого виден фон самой страницы, его браузер берёт у html или body.
    for (const el of [document.documentElement, document.body]) {
      const s = getComputedStyle(el), c = read(s.backgroundColor);
      if (picture(s.backgroundImage)) return null;
      if (c && c.a > .5) return shine(c);
    }
    return /dark/.test(getComputedStyle(document.documentElement).colorScheme) ? 18 : 255;
  };
  let said = null, on = false;
  const judge = () => {
    if (!document.body || document.hidden || innerWidth < 50) return;
    let dark = 0, light = 0;
    for (const x of [.04, .25, .5, .75, .96]) for (const y of [.12, .35, .6, .88]) {
      const v = under(innerWidth * x, innerHeight * y);
      if (v !== null) v < 100 ? dark++ : light++;
    }
    // Почти всё закрыто картинками: судим по цвету текста.
    const ink = read(getComputedStyle(document.body).color);
    const now = dark + light < 4 ? !!ink && shine(ink) > INK : dark > light;
    if (now !== said) { said = now; send(now ? 'shade1' : 'shade0'); }
  };

  const changed = new Map(), seen = new WeakSet();
  const put = (el, name, value) => {
    if (!changed.has(el)) changed.set(el, []);
    changed.get(el).push([name, el.style.getPropertyValue(name), el.style.getPropertyPriority(name)]);
    el.style.setProperty(name, value, 'important');
  };
  const pale = (list) => {
    const mid = list.reduce((s, c) => ({ r: s.r + c.r / list.length, g: s.g + c.g / list.length, b: s.b + c.b / list.length }), { r: 0, g: 0, b: 0 });
    const k = Math.max(0, (226 - shine(mid)) / Math.max(1, 255 - shine(mid)));
    return `rgb(${[mid.r, mid.g, mid.b].map((v) => Math.round(v + (255 - v) * k)).join(', ')})`;
  };
  // Фон, на котором лежит тёмный текст.
  const check = (el) => {
    for (; el && !seen.has(el); el = el.parentElement) {
      seen.add(el);
      const s = getComputedStyle(el), c = read(s.backgroundColor), image = s.backgroundImage, colors = stops(image);
      const flat = c && c.a > .5, box = () => el.getBoundingClientRect();
      if (picture(image)) {
        const b = box();
        // Текст тёмный, значит, картинка под ним светлая. Приглушаем только большие: мелкие это значки.
        if (b.width > innerWidth * .4 && b.height > 160) return put(el, 'background-image', 'linear-gradient(rgba(18, 18, 18, .86), rgba(18, 18, 18, .86)), ' + image);
        if (flat) return;
        continue;
      }
      const list = colors.length ? colors : flat ? [c] : [];
      if (!list.length) continue;
      if (!list.some((c) => shine(c) <= LIGHT && shine(c) > MID)) return;
      // Осветляем фон, и дальше движок сам делает из него тёмный того же оттенка.
      if (colors.length) put(el, 'background-image', 'none');
      return put(el, 'background-color', pale(list));
    }
  };
  const speaks = (el) => { for (const n of el.childNodes) if (n.nodeType === 3 && n.data.trim()) return true; return /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName); };
  // Частями, чтобы не задерживать страницу.
  let queue = [], busy = false;
  const work = (idle) => {
    const until = performance.now() + 6;
    while (queue.length && performance.now() < until) {
      const el = queue.pop();
      if (!el.isConnected || !speaks(el)) continue;
      const ink = read(getComputedStyle(el).color);
      if (ink && ink.a > .3 && shine(ink) < INK) check(el);
    }
    busy = false; run();
  };
  const run = () => { if (on && queue.length && !busy) { busy = true; (window.requestIdleCallback || setTimeout)(work, { timeout: 500 }); } };
  const take = (root) => { if (queue.length > 20000) return; if (root.nodeType !== 1) return; queue.push(root, ...root.getElementsByTagName('*')); };
  const added = new MutationObserver((list) => { for (const m of list) for (const n of m.addedNodes) take(n); run(); });

  Object.defineProperty(document, Symbol.for('iskra.dark'), { value: (now) => {
    if (now === on || !document.body) return;
    on = now;
    if (on) { take(document.body); added.observe(document.body, { childList: true, subtree: true }); return run(); }
    added.disconnect(); queue = [];
    for (const [el, list] of changed) { for (const [name, value, important] of list.reverse()) el.style.setProperty(name, value, important); seen.delete(el); }
    changed.clear();
  } });

  let timer = 0; const later = (wait) => { clearTimeout(timer); timer = setTimeout(judge, wait); };
  const start = () => {
    judge();
    // Сайты меняют тему классом или атрибутом на html и body.
    const theme = new MutationObserver(() => later(200));
    for (const el of [document.documentElement, document.body]) if (el) theme.observe(el, { attributes: true, attributeFilter: ['class', 'data-theme', 'data-color-mode', 'data-bs-theme', 'theme', 'dark', 'color-scheme'] });
  };
  document.readyState === 'loading' ? document.addEventListener('DOMContentLoaded', start, { once: true }) : start();
  window.addEventListener('load', () => { judge(); for (const wait of [1200, 4000]) setTimeout(judge, wait); }, { once: true });
  document.addEventListener('visibilitychange', () => later(200));
  // Тёмный вид только что включили: сайт мог сам перейти на тёмную тему.
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => later(300));
})();
