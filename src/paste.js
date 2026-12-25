// Вставляет вопрос в поле чата. Отправляет его сам пользователь.
((text) => {
  const answer = (ok) => document[Symbol.for('iskra.player')]?.tell('pick', ok ? 'ok' : 'fail');
  let tries = 60;
  const put = () => {
    const seen = (e) => e.offsetWidth > 120 && e.offsetHeight > 10 && !e.disabled && !e.readOnly;
    const box = [...document.querySelectorAll('textarea,[contenteditable=true],[role=textbox]')].filter(seen).pop();
    if (!box) return tries-- ? setTimeout(put, 250) : answer(false);
    box.focus();
    answer(document.execCommand('insertText', false, text));
  };
  put();
})(__TEXT__);
