// Вырезает рекламу YouTube. Плеер узнаёт о ней из ответа сервера, поэтому убираем её
// оттуда раньше, чем ответ увидит страница. Если ролик всё же начался, перематываем его в конец.
if (__ADS__ && /(^|\.)youtube(-nocookie)?\.com$/.test(location.hostname)) (() => {
  const junk = ['adPlacements', 'adSlots', 'playerAds', 'adBreakHeartbeatParams', 'adBreakParams'];
  const clean = (o, depth = 0) => {
    if (!o || typeof o !== 'object') return o;
    for (const k of junk) if (k in o) delete o[k];
    if (depth < 2) {
      if (Array.isArray(o)) { if (o.length < 12) for (const x of o) clean(x, depth + 1); }
      else { clean(o.playerResponse, depth + 1); clean(o.response, depth + 1); }
    }
    return o;
  };
  JSON.parse = new Proxy(JSON.parse, { apply: (f, self, args) => clean(Reflect.apply(f, self, args)) });
  Response.prototype.json = new Proxy(Response.prototype.json, { apply: (f, self, args) => Reflect.apply(f, self, args).then((o) => clean(o)) });
  let first;
  Object.defineProperty(window, 'ytInitialPlayerResponse', { configurable: true, get: () => first, set: (v) => { first = clean(v); } });

  const skip = () => {
    const player = document.getElementById('movie_player');
    if (!player || !player.classList.contains('ad-showing')) return;
    const button = player.querySelector('.ytp-skip-ad-button, .ytp-ad-skip-button, .ytp-ad-skip-button-modern');
    if (button) button.click();
    const video = player.querySelector('video');
    if (video && isFinite(video.duration) && video.duration > 0) video.currentTime = video.duration;
  };
  let watched = null;
  const attach = () => {
    const player = document.getElementById('movie_player');
    if (!player || player === watched) return;
    watched = player;
    // Событие, а не таймер: пока рекламы нет, код спит.
    new MutationObserver(skip).observe(player, { attributes: true, attributeFilter: ['class'] });
    player.addEventListener('durationchange', skip, true);
    skip();
  };
  document.addEventListener('DOMContentLoaded', attach);
  document.addEventListener('yt-navigate-finish', attach);
  document.addEventListener('playing', attach, true);
  // Окно «Блокировщики рекламы запрещены» убираем и продолжаем ролик.
  document.addEventListener('yt-popup-opened', () => setTimeout(() => {
    const box = document.querySelector('ytd-enforcement-message-view-model')?.closest('tp-yt-paper-dialog');
    if (!box) return;
    box.remove(); document.querySelector('tp-yt-iron-overlay-backdrop')?.remove();
    document.querySelector('#movie_player video')?.play();
  }, 50), true);
})();
