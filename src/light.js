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
