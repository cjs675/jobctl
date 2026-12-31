const small = matchMedia('(max-width: 940px)');
const tree = document.querySelector<HTMLElement>('#tree')!;
const toggles = document.querySelectorAll<HTMLButtonElement>('[data-explorer]');
function setExplorer(open: boolean) {
  tree.hidden = !open;
  toggles.forEach(el => el.setAttribute('aria-expanded', String(open)));
}
setExplorer(!small.matches);
toggles.forEach(el => el.onclick = () => setExplorer(tree.hidden));
small.onchange = () => setExplorer(!small.matches);
document.querySelector('.tabs [aria-current]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });

const theme = document.querySelector('#theme')!;
const root = document.documentElement;
theme.textContent = root.dataset.theme || 'Mint';
document.querySelectorAll<HTMLButtonElement>('[data-theme-button]').forEach(el => {
  el.onclick = () => {
    const next = theme.textContent === 'Mint' ? 'Dracula' : 'Mint';
    root.dataset.theme = next;
    theme.textContent = next;
    try { localStorage.setItem('theme', next); } catch {}
  };
});

const palette = document.querySelector<HTMLDialogElement>('#palette')!;
const input = palette.querySelector('input')!;
const results = [...palette.querySelectorAll('a')];
const empty = palette.querySelector('p')!;
function filter() {
  const query = input.value.trim().toLowerCase();
  for (const link of results) link.hidden = !link.textContent!.toLowerCase().includes(query);
  empty.hidden = results.some(link => !link.hidden);
}
function openPalette() {
  input.value = '';
  filter();
  palette.showModal();
}
input.oninput = filter;
document.querySelectorAll<HTMLButtonElement>('[data-search]').forEach(el => el.onclick = openPalette);
document.querySelectorAll<HTMLDialogElement>('dialog').forEach(dialog => {
  dialog.onclick = e => { if (e.target === dialog) dialog.close(); };
  dialog.querySelector<HTMLButtonElement>('[data-close]')!.onclick = () => dialog.close();
});
palette.onkeydown = e => {
  const items = results.filter(link => !link.hidden);
  if (e.key === 'Enter' && document.activeElement === input) items[0]?.click();
  if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
  e.preventDefault();
  const i = items.findIndex(item => item === document.activeElement);
  if (e.key === 'ArrowUp') (i <= 0 ? input : items[i-1]).focus();
  else (items[i+1] || input).focus();
};
document.addEventListener('keydown', e => {
  if (e.key === 'Escape' && small.matches && !document.querySelector('dialog[open]')) setExplorer(false);
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
    e.preventDefault();
    if (palette.open) palette.close();
    else if (!document.querySelector('dialog[open]')) openPalette();
  }
});
if (!/Mac|iPhone|iPad/.test(navigator.platform)) {
  document.querySelector('header [data-search]')?.setAttribute('aria-label', 'Open command palette Ctrl K');
  document.querySelectorAll('kbd').forEach(k => k.textContent = 'Ctrl K');
}
