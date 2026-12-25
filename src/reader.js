// Режим чтения: находит статью и показывает только её. Повторный вызов закрывает.
(() => {
  const key = Symbol.for('iskra.reader'), old = document[key];
  if (old) { old.close(); return; }
  const skip = /comment|sidebar|share|social|related|recommend|promo|banner|advert|subscribe|cookie|breadcrumb|footer|menu|nav|popup|widget/i;
  const textOf = (e) => (e.innerText || '').trim();
  const visible = (e) => e.getClientRects().length > 0;
  // Очки получает родитель абзацев: чем больше связного текста и меньше ссылок, тем вероятнее это статья.
  const scores = new Map();
  for (const p of document.querySelectorAll('p, blockquote, pre, li, article div')) {
    if (!visible(p) || (p.tagName === 'DIV' && p.children.length)) continue;
    const text = textOf(p);
    if (text.length < 40) continue;
    const links = [...p.querySelectorAll('a')].reduce((n, a) => n + textOf(a).length, 0);
    const worth = (1 + Math.min(text.length / 100, 4) + (text.match(/[,.;:]/g) || []).length * 0.3) * (1 - links / text.length) * (p.tagName === 'LI' ? 0.4 : 1);
    for (let e = p.parentElement, k = 1; e && k > 0.2; e = e.parentElement, k /= 2) scores.set(e, (scores.get(e) || 0) + worth * k);
  }
  let best = null, top = 0;
  for (const [e, n] of scores) {
    const bad = skip.test(e.className + ' ' + e.id) ? 0.3 : 1, good = /^(ARTICLE|MAIN)$/.test(e.tagName) ? 1.3 : 1;
    if (n * bad * good > top) { top = n * bad * good; best = e; }
  }

  const host = document.createElement('div'), root = host.attachShadow({ mode: 'closed' }), css = new CSSStyleSheet();
  host.style.cssText = 'all:initial;position:fixed;inset:0;z-index:2147483647';
  const make = (tag, cls, parent, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text) e.textContent = text; parent.append(e); return e; };
  if (!best || top < 12) {
    host.style.cssText = 'all:initial;position:fixed;left:50%;top:24px;transform:translateX(-50%);z-index:2147483647;background:#1c1f22;color:#fff;font:15px system-ui;padding:12px 18px;border-radius:10px';
    root.append('На этой странице нет статьи'); document.documentElement.append(host); setTimeout(() => host.remove(), 2500); return;
  }

  // Статью собираем заново из разрешённых тегов: стили, скрипты и формы сайта сюда не попадают.
  const allowed = new Set('P,H1,H2,H3,H4,H5,H6,UL,OL,LI,BLOCKQUOTE,PRE,CODE,A,STRONG,EM,B,I,U,S,SUB,SUP,BR,HR,FIGURE,FIGCAPTION,TABLE,THEAD,TBODY,TR,TD,TH,DL,DT,DD,Q,TIME'.split(','));
  const drop = new Set('SCRIPT,STYLE,NOSCRIPT,NAV,FOOTER,FORM,BUTTON,INPUT,SELECT,TEXTAREA,IFRAME,ASIDE,SVG,CANVAS,TEMPLATE,DIALOG'.split(','));
  const seen = new Set();
  const copy = (from, to) => {
    for (const n of from.childNodes) {
      if (n.nodeType === 3) { if (n.data.trim() || to.childNodes.length) to.append(n.data); continue; }
      if (n.nodeType !== 1) continue;
      const tag = n.tagName.toUpperCase();
      if (drop.has(tag) || (!visible(n) && tag !== 'BR') || (n !== best && skip.test(n.className + ' ' + n.id) && textOf(n).length < 600)) continue;
      if (tag === 'IMG') {
        const src = n.currentSrc || n.src;
        if (/^https?:/.test(src) && !seen.has(src) && n.naturalWidth > 120) { seen.add(src); const i = make('img', '', to); i.src = src; i.alt = n.alt || ''; i.loading = 'lazy'; }
      } else if (allowed.has(tag)) {
        const e = document.createElement(tag);
        if (tag === 'A' && /^https?:/.test(n.href)) e.href = n.href;
        copy(n, e);
        if (e.childNodes.length || tag === 'BR' || tag === 'HR') to.append(e);
      } else {
        const block = getComputedStyle(n).display !== 'inline', inside = block && ![...n.children].some((c) => getComputedStyle(c).display !== 'inline');
        if (inside && textOf(n)) { const p = make('p', '', to); copy(n, p); if (!p.childNodes.length) p.remove(); } else copy(n, to);
      }
    }
  };
  let size = __SIZE__, look = '__LOOK__';
  css.replaceSync(`
    :host { --b: #17191b; --t: #d9dcde; --d: #8f979d; --l: #ff9b6b; } .light { --b: #fbfaf7; --t: #26282a; --d: #6d7377; --l: #b8400f; } .sepia { --b: #f3e9d6; --t: #43372a; --d: #83745f; --l: #9b4a16; }
    * { box-sizing: border-box; }
    .page { position: absolute; inset: 0; overflow: auto; background: var(--b); color: var(--t); font: var(--s)/1.65 Georgia, "Times New Roman", serif; }
    article { max-width: 34em; margin: 0 auto; padding: 64px 24px 120px; overflow-wrap: break-word; }
    h1, h2, h3, h4, h5, h6 { font-family: "Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif; line-height: 1.25; margin: 1.6em 0 .5em; } .title { font-size: 1.9em; margin: 0 0 .3em; letter-spacing: -.02em; }
    .from { color: var(--d); font: 14px system-ui, sans-serif; margin-bottom: 2.2em; } p { margin: 0 0 1em; } a { color: var(--l); }
    img { max-width: 100%; height: auto; border-radius: 8px; display: block; margin: 1.4em auto; } figcaption { color: var(--d); font-size: .82em; text-align: center; }
    blockquote { margin: 1.2em 0; padding-left: 1em; border-left: 3px solid var(--l); } pre { overflow: auto; padding: 14px; background: #8882; border-radius: 8px; } pre, code { font: .86em/1.5 Consolas, monospace; }
    table { display: block; overflow: auto; border-collapse: collapse; margin: 1.2em 0; } td, th { border: 1px solid #8885; padding: 6px 10px; text-align: left; }
    .tools { position: fixed; top: 14px; right: 22px; display: flex; gap: 4px; } button { font: 15px system-ui, sans-serif; min-width: 36px; height: 34px; padding: 0 10px; border: 0; border-radius: 9px; background: #8883; color: var(--t); cursor: pointer; } button:hover { background: #8886; }`);
  root.adoptedStyleSheets = [css];
  const page = make('div', 'page', root), article = make('article', '', page), tools = make('div', 'tools', page);
  const title = (document.querySelector('h1') && textOf(document.querySelector('h1'))) || document.title;
  make('h1', 'title', article, title);
  const body = make('div', '', article); copy(best, body);
  for (const h of body.querySelectorAll('h1')) if (textOf(h) === '' || h.textContent.trim() === title) h.remove();
  const words = body.textContent.split(/\s+/).length;
  article.insertBefore(Object.assign(document.createElement('div'), { className: 'from', textContent: location.hostname.replace(/^www\./, '') + ' · читать ' + Math.max(1, Math.round(words / 180)) + ' мин' }), body);
  const paint = () => { page.className = 'page ' + look; page.style.setProperty('--s', size + 'px'); };
  const button = (text, label, run) => { const b = make('button', '', tools, text); b.title = label; b.setAttribute('aria-label', label); b.onclick = run; };
  button('А−', 'Мельче', () => { size = Math.max(14, size - 1); paint(); }); button('А+', 'Крупнее', () => { size = Math.min(30, size + 1); paint(); });
  button('Фон', 'Сменить фон', () => { look = { dark: 'light', light: 'sepia', sepia: 'dark' }[look]; paint(); });
  const scroll = document.documentElement.style.overflow;
  const close = () => { host.remove(); document.documentElement.style.overflow = scroll; document.removeEventListener('keydown', esc, true); delete document[key]; };
  const esc = (e) => { if (e.key === 'Escape') { e.stopPropagation(); close(); } };
  button('✕', 'Закрыть (Esc)', close);
  document.addEventListener('keydown', esc, true); document.documentElement.style.overflow = 'hidden';
  paint(); document.documentElement.append(host); document[key] = { close };
})();
