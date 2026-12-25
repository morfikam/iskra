// Прячет рекламные блоки. Страница сообщает классы и id, которые на ней встретились,
// браузер отвечает, какие из них рекламные.
if (__ADS__ && /^https?:$/.test(location.protocol)) (() => {
  const sheet = new CSSStyleSheet(), seen = new Set();
  let classes = [], ids = [], timer = 0, done = false, used = false;
  const keep = () => { if (used && !document.adoptedStyleSheets.includes(sheet)) document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet]; };
  Object.defineProperty(document, Symbol.for('iskra.hide'), { value: (list, enough) => {
    // Каждый селектор отдельным правилом: один незнакомый не сломает остальные.
    for (const s of list) try { sheet.insertRule(s + '{display:none!important}', sheet.cssRules.length); used = true; } catch {}
    if (enough) { done = true; watcher.disconnect(); }
    keep();
  } });
  const add = (list, kind, name) => { const key = kind + name; if (name && name.length < 100 && !seen.has(key)) { seen.add(key); list.push(name); } };
  const collect = (el) => {
    if (el.id) add(ids, '#', String(el.id));
    if (el.classList) for (const c of el.classList) add(classes, '.', c);
  };
  const flush = () => {
    timer = 0; keep();
    if (!classes.length && !ids.length) return;
    send('css' + JSON.stringify([classes, ids])); classes = []; ids = [];
    // Сайты, которые бесконечно выдумывают новые классы, дальше не проверяем.
    if (seen.size > 12000) { done = true; watcher.disconnect(); }
  };
  const later = () => { if (!timer) timer = setTimeout(flush, 250); };
  const watcher = new MutationObserver((changes) => {
    for (const c of changes) for (const n of c.addedNodes) if (n.nodeType === 1) { collect(n); for (const el of n.getElementsByTagName('*')) collect(el); }
    later();
  });
  send('css[[],[]]');
  watcher.observe(document, { childList: true, subtree: true });
  for (const wait of [1000, 3000, 8000]) setTimeout(keep, wait);
})();
