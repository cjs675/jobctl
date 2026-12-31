const picker = document.querySelector<HTMLDialogElement>('#theme-picker')!;
const query = picker.querySelector('input')!;
const options = [...picker.querySelectorAll<HTMLElement>('[role=option]')];
const empty = picker.querySelector<HTMLElement>('[role=status]')!;
const label = document.querySelector('#theme')!;
const root = document.documentElement;
let saved = root.dataset.theme!;
let visible = options;
let active: HTMLElement | undefined;

function apply(name: string) {
  root.dataset.theme = name;
  label.textContent = name;
}

function preview(option?: HTMLElement) {
  active?.setAttribute('aria-selected', 'false');
  active = option;
  if (active) {
    active.setAttribute('aria-selected', 'true');
    query.setAttribute('aria-activedescendant', active.id);
    active.scrollIntoView({ block: 'nearest' });
  } else {
    query.removeAttribute('aria-activedescendant');
  }
  apply(active?.dataset.name ?? saved);
}

function save(option: HTMLElement) {
  saved = option.dataset.name!;
  apply(saved);
  try { localStorage.setItem('theme', saved); } catch { /* Keep this page usable without storage. */ }
  picker.close();
}

function filter() {
  const text = query.value.toLowerCase().replace(/[-_]/g, ' ').trim();
  visible = options.filter(option => {
    option.hidden = !option.dataset.name!.toLowerCase().includes(text);
    return !option.hidden;
  });
  empty.hidden = visible.length > 0;
}

function openPicker(keyboard: boolean) {
  query.value = '';
  filter();
  for (const option of options) option.toggleAttribute('data-saved', option.dataset.name === saved);
  picker.showModal();
  // Avoid opening a software keyboard over the choices when tapped.
  if (keyboard || !matchMedia('(pointer: coarse)').matches) query.focus();
  preview(options.find(option => option.dataset.name === saved));
}

apply(saved);
// A page restored from the back/forward cache can predate another page's choice.
window.addEventListener('pageshow', event => {
  if (!event.persisted) return;
  try {
    const name = localStorage.getItem('theme');
    if (name && options.some(option => option.dataset.name === name)) saved = name;
  } catch {}
  picker.close();
  apply(saved);
});
document.querySelectorAll<HTMLButtonElement>('[data-theme-button]').forEach(button => {
  button.onclick = event => openPicker(event.detail === 0);
});
document.addEventListener('keydown', event => {
  if (event.defaultPrevented || event.isComposing || event.repeat || event.ctrlKey ||
      event.metaKey || event.altKey || event.key.toLowerCase() !== 't' ||
      document.querySelector('dialog[open]')) return;
  const target = event.target;
  if (target instanceof HTMLElement && (target.isContentEditable ||
      target.matches('input:not([type=radio]), textarea, select'))) return;
  event.preventDefault();
  openPicker(true);
});

picker.onclose = () => apply(saved);
query.oninput = () => {
  filter();
  preview(visible[0]);
};
for (const option of options) {
  option.onpointermove = event => {
    if (event.pointerType === 'mouse' && active !== option) preview(option);
  };
  option.onclick = () => save(option);
}
picker.onkeydown = event => {
  if (event.isComposing || event.ctrlKey || event.metaKey || event.altKey) return;
  const { key } = event;
  if (key === 'Enter' && event.target === query) {
    event.preventDefault();
    if (active) save(active);
    return;
  }
  const down = key === 'ArrowDown' || (key === 'Tab' && !event.shiftKey) || (!query.value && key === 'j');
  const up = key === 'ArrowUp' || (key === 'Tab' && event.shiftKey) || (!query.value && key === 'k');
  if (!up && !down) return;
  event.preventDefault();
  query.focus();
  if (active && visible.length) {
    const index = visible.indexOf(active) + (down ? 1 : -1);
    preview(visible[(index + visible.length) % visible.length]);
  }
};
