'use strict';

const main = document.querySelector('main');
const feedback = document.createElement('p');
feedback.id = 'copy-feedback';
feedback.className = 'sr-only';
feedback.setAttribute('role', 'status');
main?.prepend(feedback);
const announce = (text) => { feedback.textContent = text; };

for (const button of document.querySelectorAll('button[data-copy]')) {
  if (!navigator.clipboard) continue;
  button.hidden = false;
  button.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(button.dataset.copy);
      button.firstChild.textContent = '已复制';
      announce('编号已复制。');
    } catch {
      announce('未能自动复制，请手动选取编号。');
    }
  });
}

const preset = document.querySelector('[data-preset]');
if (preset) {
  const fields = preset.form;
  const basis = fields.elements.basis;
  const toggle = (control, show) => {
    control.disabled = !show;
    control.closest('label').hidden = !show;
  };
  const updateDates = () => {
    const dated = basis.value !== 'undated';
    toggle(preset, dated);
    toggle(fields.elements.anchor, dated && preset.value !== 'custom');
    for (const control of fields.querySelectorAll('[data-custom]')) {
      toggle(control, dated && preset.value === 'custom');
    }
  };
  basis.addEventListener('change', updateDates);
  preset.addEventListener('change', updateDates);
  updateDates();
}

document.addEventListener('submit', (event) => {
  if (event.submitter?.hasAttribute('data-remove') && !window.confirm('确定移除这条记录？此操作会留下审计记录。')) {
    event.preventDefault();
    return;
  }
  feedback.className = 'notice';
  announce(event.target.method === 'post' ? '正在提交…' : '正在查询…');
});

if (document.body.hasAttribute('data-private')) {
  // Never show a private bfcache snapshot on Back/Forward, even after logout in another tab.
  addEventListener('pagehide', (event) => {
    if (event.persisted) document.body.dataset.rechecking = '';
  });
  addEventListener('pageshow', (event) => {
    if (event.persisted) location.reload();
  });
  document.addEventListener('visibilitychange', async () => {
    if (document.visibilityState !== 'visible') return;
    document.body.dataset.rechecking = '';
    try {
      const result = await fetch('/session', {cache: 'no-store', redirect: 'error'});
      if (result.status !== 204) return location.reload();
      delete document.body.dataset.rechecking;
    } catch {
      location.reload();
    }
  });
}

if ('serviceWorker' in navigator && window.isSecureContext) {
  navigator.serviceWorker.register('/sw.js').catch(() => {});
}
