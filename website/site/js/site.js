'use strict';

const lightbox = document.getElementById('screenshot-lightbox');
if (typeof lightbox?.showModal === 'function') {
  const frame = lightbox.querySelector('[data-screenshot-frame]');
  const image = new Image();
  image.className = 'pointer-events-auto h-auto w-auto max-h-full max-w-full rounded';
  frame.append(image);

  document.querySelectorAll('a[data-screenshot]').forEach(link => {
    link.setAttribute('aria-haspopup', 'dialog');
    link.addEventListener('click', event => {
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      image.alt = link.querySelector('img').alt;
      image.src = link.href;
      lightbox.showModal();
    });
  });

  lightbox.addEventListener('click', event => {
    if (event.target === lightbox) lightbox.close();
  });
}

document.addEventListener('click', async event => {
  const button = event.target.closest('button[data-copy]');
  if (!button) return;
  const source = document.getElementById(button.dataset.copy);
  if (!source) return;
  const status = document.getElementById(`${source.id}-status`) ?? document.getElementById('copy-status');
  try {
    await navigator.clipboard.writeText(source.textContent);
    if (status) status.textContent = 'Copied to clipboard.';
    if (!button.hasAttribute('aria-label')) button.textContent = 'Copied';
  } catch {
    if (status) status.textContent = 'Copy unavailable. Select the command text and copy it manually.';
  }
});

// Native page navigation works without JavaScript; this only marks the current guide.
document.querySelectorAll('[data-docs-nav]').forEach(navigation => {
  const link = [...navigation.querySelectorAll('a')].find(a => a.pathname === navigation.dataset.currentPage);
  if (link) {
    link.setAttribute('aria-current', 'page');
    const chapters = document.createElement('ul');
    chapters.className = 'pl-sm text-sm list-none';
    document.querySelectorAll('.docs-content h2[id]').forEach(heading => {
      const item = document.createElement('li');
      const anchor = document.createElement('a');
      anchor.href = '#' + heading.id;
      anchor.textContent = heading.textContent;
      anchor.className = 'block px-xs py-xs no-underline text-dark';
      item.append(anchor);
      chapters.append(item);
    });
    link.after(chapters);
    const sidebar = navigation.closest('.docs-sidebar');
    if (sidebar) sidebar.scrollTop = Math.max(0, link.offsetTop - sidebar.offsetTop - 120);
  }
});
