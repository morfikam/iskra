// Замечает форму входа и просит браузер подставить сохранённый пароль.
// Спрашивает только после живого движения мыши или нажатия: скрытая вкладка пароль не получит.
if (__FILL__ && /^https?:$/.test(location.protocol)) (() => {
  let asked = new WeakSet(), last = 0;
  // Вернулись кнопкой «назад»: поле пароля движок очищает, спрашиваем заново.
  window.addEventListener('pageshow', (e) => { if (e.persisted) asked = new WeakSet(); });
  const seen = (e) => e.offsetWidth > 0 && e.offsetHeight > 0 && !e.disabled && !e.readOnly;
  const look = (e) => {
    const now = Date.now(); if (!e.isTrusted || now - last < 350) return; last = now;
    const secrets = [...document.querySelectorAll('input[type=password]')].filter(seen);
    // Два пароля или «новый пароль» это регистрация или смена, туда старый не нужен.
    if (secrets.length > 1 || secrets.some((s) => s.autocomplete === 'new-password')) return;
    const names = [...document.querySelectorAll('input:not([type]),input[type=text],input[type=email],input[type=tel]')].filter(seen);
    let field = secrets[0], name;
    if (field) name = names.filter((n) => n.form === field.form && n.compareDocumentPosition(field) & 4).pop();
    else {
      // Вход в два шага: сначала только логин.
      const page = /log-?in|sign-?in|auth|identifier|account|passport/i.test(location.hostname + location.pathname);
      field = name = names.find((n) => /username/.test(n.autocomplete)) || (page && names.find((n) => /user|login|e-?mail|phone|identifier/i.test([n.name, n.id, n.autocomplete, n.type].join(' '))));
    }
    if (!field || field.value || asked.has(field)) return;
    asked.add(field); send('login=' + (name && name.value ? name.value.slice(0, 200) : ''));
  };
  for (const kind of ['pointermove', 'pointerdown', 'keydown', 'focusin']) window.addEventListener(kind, look, { capture: true, passive: true });
})();
