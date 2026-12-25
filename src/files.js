// Собирает картинки, видео и звук, которые есть на странице, и отвечает списком.
(() => {
  const found = new Map();
  const full = (u) => { try { return new URL(u, document.baseURI).href; } catch { return ''; } };
  const add = (kind, address, w, h, more) => {
    const url = full(address);
    if (!/^(https?:|data:image\/)/.test(url) || url.length > 60000 || found.size > 400) return;
    const old = found.get(url); if (!old || (w || 0) > old.w) found.set(url, { kind, url, w: Math.round(w) || 0, h: Math.round(h) || 0, ...more });
  };
  // Из нескольких размеров берём самый большой.
  const largest = (set) => (set || '').split(/,\s+/).map((s) => s.trim().split(/\s+/)).map(([u, d]) => [u, parseFloat(d) || 1]).sort((a, b) => b[1] - a[1])[0];
  for (const i of document.images) {
    if (i.naturalWidth < 100 || i.naturalHeight < 60) continue;
    const big = largest(i.srcset), link = i.closest('a[href]');
    if (link && /\.(jpe?g|png|webp|gif|avif)(\?|$)/i.test(link.href)) add('image', link.href, i.naturalWidth, i.naturalHeight, { small: i.currentSrc || i.src });
    else add('image', big && big[0] ? big[0] : i.currentSrc || i.src, i.naturalWidth, i.naturalHeight, { small: i.currentSrc || i.src });
  }
  let left = 4000;
  for (const e of document.body ? document.body.getElementsByTagName('*') : []) {
    if (!left--) break;
    if (e.offsetWidth < 150 || e.offsetHeight < 100) continue;
    const m = /url\("([^"]+)"\)/.exec(getComputedStyle(e).backgroundImage); if (m) add('image', m[1], e.offsetWidth, e.offsetHeight);
  }
  let streams = 0;
  for (const m of new Set([...document.querySelectorAll('video,audio'), ...(document[Symbol.for('iskra.player')]?.all() || [])])) {
    const kind = m.tagName === 'AUDIO' ? 'audio' : 'video', list = [m.currentSrc || m.src, ...[...m.querySelectorAll('source')].map((s) => s.src)].filter(Boolean);
    const plain = list.filter((u) => /^https?:/.test(full(u)) && !/\.(m3u8|mpd)(\?|$)/i.test(u));
    if (plain.length) for (const u of plain) add(kind, u, m.videoWidth, m.videoHeight, { small: m.poster || '' }); else if (list.length || m.srcObject) streams++;
  }
  const list = [...found.values()].sort((a, b) => (a.kind === 'image') - (b.kind === 'image') || b.w * b.h - a.w * a.h);
  let text = JSON.stringify({ list, streams });
  while (text.length > 190000 && list.length) { list.length = list.length >> 1; text = JSON.stringify({ list, streams }); }
  document[Symbol.for('iskra.player')]?.tell('files', text);
})();
