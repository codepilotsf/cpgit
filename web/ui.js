'use strict';
const inviteForm = document.querySelector('#invite-form');
if (inviteForm) previewInvitation(inviteForm);

async function previewInvitation(form) {
  const token = location.hash.slice(1);
  history.replaceState(null, '', '/invite');
  const status = document.querySelector('#invite-status');
  const fallback = document.querySelector('#invite-fallback');
  const unavailable = 'This invitation is invalid, has expired or was already used.';
  if (!/^[a-f0-9]{64}$/.test(token)) {
    status.textContent = unavailable;
    return;
  }
  status.textContent = 'Checking your invitation…';
  try {
    const response = await fetch('/invite/preview', {
      method: 'POST',
      body: new URLSearchParams({csrf: form.elements.csrf.value, token})
    });
    if (response.status === 409) {
      status.textContent = 'You’re signed in to another account. Sign out and reopen the invitation.';
      fallback.href = '/repositories';
      fallback.textContent = 'Back to repositories';
      return;
    }
    if (response.status === 401) {
      status.textContent = unavailable;
      return;
    }
    if (!response.ok) throw new Error();
    const {email} = await response.json();
    const button = form.querySelector('button');
    status.textContent = 'Check that this is your email address. You’ll stay signed in for up to 30 days.';
    button.textContent = 'Continue as ' + email;
    form.addEventListener('formdata', event => event.formData.set('token', token));
    button.disabled = false;
    form.hidden = false;
  } catch {
    status.textContent = 'We couldn’t check this invitation. Reopen it from your email or sign in with a code.';
  }
}

const branchSelect = document.querySelector('#branch-select');
branchSelect?.addEventListener('change', () => branchSelect.form.requestSubmit());

let copyTimer;
function copyFeedback(button, message) {
  const status = button.closest('.clone-control')?.querySelector('[role=status]');
  if (!status) {
    button.textContent = message;
    return;
  }
  status.textContent = message;
  clearTimeout(copyTimer);
  copyTimer = setTimeout(() => { status.textContent = ''; }, 2500);
}

document.addEventListener('click', async event => {
  const copy = event.target.closest('button[data-copy]');
  if (!copy) return;
  const target = copy.dataset.copyTarget ? document.querySelector(copy.dataset.copyTarget) : document.querySelector('#clone-url');
  if (!target) { copyFeedback(copy, 'Copy unavailable'); return; }
  const value = 'value' in target ? target.value : target.textContent;
  try { await navigator.clipboard.writeText(value); copyFeedback(copy, 'Copied'); }
  catch {
    // Select the original text, including Markdown formatting and line breaks.
    if (copy.dataset.copyTarget) {
      const header = copy.closest('.file-header');
      let source = header.nextElementSibling;
      if (!source.matches('textarea')) {
        source = document.createElement('textarea');
        source.readOnly = true;
        source.rows = 5;
        source.setAttribute('aria-label', 'File contents for manual copy');
        source.value = value;
        header.after(source);
      }
      source.focus();
      source.select();
    } else {
      window.getSelection().selectAllChildren(target);
    }
    copyFeedback(copy, 'Copy selection manually');
  }
});
const importForm = document.querySelector('#import-form');
if (importForm) importForm.addEventListener('submit', async event => {
  event.preventDefault();
  const status = document.querySelector('#import-status');
  const submit = importForm.querySelector('button[type=submit]');
  const csrf = importForm.elements.csrf.value;
  const send = async (action, body) => {
    const response = await fetch('/api/upload/' + action, {method:'POST', headers:{'Content-Type':'application/json','X-CSRF-Token':csrf}, body:JSON.stringify(body)});
    if (!response.ok) throw new Error('Upload could not continue. Check your session, file and storage limits. Retained partial uploads require administrator review.');
    return response.json();
  };
  submit.disabled = true;
  try {
    const file = document.querySelector('#bundle').files[0];
    const manifestFile = document.querySelector('#manifest').files[0];
    if (!file || !manifestFile || manifestFile.size > 512 * 1024) throw new Error('Choose a bundle and a manifest no larger than 512 KiB.');
    const manifest = JSON.parse(await manifestFile.text());
    if (file.size !== manifest.bundle_bytes) throw new Error('The bundle size does not match the manifest.');
    status.textContent = 'Preparing upload…';
    let upload_id = importForm.elements.upload_id.value;
    let offset = 0;
    if (upload_id) {
      const saved = await send('status', {upload_id});
      const canonical = value => value && typeof value === 'object' ? (Array.isArray(value) ? value.map(canonical) : Object.fromEntries(Object.entries(value).sort(([a],[b]) => a.localeCompare(b)).map(([k,v]) => [k,canonical(v)]))) : value;
      if (JSON.stringify(canonical(saved.manifest)) !== JSON.stringify(canonical(manifest))) throw new Error('Choose the exact manifest used for the retained upload.');
      offset = saved.next_offset;
    } else {
      ({upload_id} = await send('start', {manifest}));
      importForm.elements.upload_id.value = upload_id;
    }
    while (offset < file.size) {
      const bytes = new Uint8Array(await file.slice(offset, offset + 256 * 1024).arrayBuffer());
      let binary = ''; for (let i = 0; i < bytes.length; i += 8192) binary += String.fromCharCode(...bytes.subarray(i, i + 8192));
      const result = await send('chunk', {upload_id, offset, data:btoa(binary)});
      if (result.next_offset !== offset + bytes.length) throw new Error('The upload offset changed. Stop and ask the administrator to inspect the retained upload.');
      offset = result.next_offset;
      status.textContent = 'Uploaded ' + Math.round(offset / Math.max(file.size, 1) * 100) + '%';
    }
    await send('finish', {upload_id});
    importForm.elements.upload_id.value = upload_id;
    importForm.submit();
  } catch (error) { status.textContent = error.message; submit.disabled = false; }
});
if (document.querySelector('[data-operation-pending]')) setTimeout(() => location.reload(), 5000);

if (matchMedia('(max-width:820px)').matches && new URLSearchParams(location.search).has('selected')) document.querySelector('#repository-summary')?.scrollIntoView();

// Named Zjax actions keep filtering compatible with script-src 'self'.
if (window.zjax && document.querySelector('#repository-filters')) {
  zjax.transitions = false;
  let pending;
  let generation = 0;
  zjax.actions.repositoryFilters = {
    search($) {
      if (!$.event.isComposing) return this.apply($);
    },
    async apply($) {
      const form = $().closest('form');
      const status = document.querySelector('#repository-filter-status');
      const current = ++generation;
      pending?.abort();
      pending = new AbortController();
      const url = new URL(form.action);
      url.search = new URLSearchParams(new FormData(form)).toString();
      if (!url.searchParams.get('after')) url.searchParams.delete('after');
      document.querySelector('#repository-results').setAttribute('aria-busy', 'true');
      status.textContent = 'Updating repositories…';
      try {
        const response = await fetch(url, { signal: pending.signal, cache: 'no-store' });
        if (current !== generation) return;
        if (new URL(response.url).pathname === '/login') {
          location.assign(response.url);
          return;
        }
        if (!response.ok) throw new Error('Repository request failed');
        const html = await response.text();
        if (current !== generation) return;
        const results = new DOMParser().parseFromString(html, 'text/html').querySelector('#repository-results');
        if (!results) throw new Error('Repository results unavailable');
        document.querySelector('#repository-results').replaceWith(results);
        zjax.parse(results);
        history.replaceState(null, '', url);
        const count = Number(results.dataset.count);
        status.textContent = count + (count === 1 ? ' repository' : ' repositories') + ' on this page.';
      } catch (error) {
        if (current === generation && error.name !== 'AbortError') {
          status.textContent = 'Could not update repositories. Try again or reload the page.';
        }
      } finally {
        if (current === generation) document.querySelector('#repository-results').removeAttribute('aria-busy');
      }
    }
  };
}

const accountMenu = document.querySelector('details.account-menu');
if (accountMenu) {
  document.addEventListener('click', event => {
    if (!accountMenu.contains(event.target)) accountMenu.open = false;
  });
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && accountMenu.open) {
      accountMenu.open = false;
      accountMenu.querySelector('summary').focus();
    }
  });
}
