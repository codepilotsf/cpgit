'use strict';
document.addEventListener('click', async event => {
  const button = event.target.closest('button[data-copy]');
  if (!button) return;
  const source = document.getElementById(button.dataset.copy);
  if (!source) return;
  const status = document.getElementById('copy-status');
  try {
    await navigator.clipboard.writeText(source.textContent);
    if (status) status.textContent = 'Copied. Replace the example values before running.';
    button.textContent = 'Copied';
  } catch {
    if (status) status.textContent = 'Copy unavailable. Select the command text and copy it manually.';
  }
});
