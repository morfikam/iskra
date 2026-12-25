// Отдаёт выделенный текст. Если ничего не выделено и нужен пересказ, берёт текст страницы.
(() => {
  const field = document.activeElement, chosen = field && /^(TEXTAREA|INPUT)$/.test(field.tagName) && field.type !== 'password' && field.selectionEnd > field.selectionStart ? field.value.slice(field.selectionStart, field.selectionEnd) : '';
  let text = String(getSelection()).trim() || chosen;
  if (!text && __WHOLE__) text = (document.querySelector('article') || document.querySelector('main,[role=main]') || document.body)?.innerText || '';
  document[Symbol.for('iskra.player')]?.tell('pick', text.replace(/\n{3,}/g, '\n\n').trim().slice(0, 12000));
})();
