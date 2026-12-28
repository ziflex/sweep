const root = document.documentElement;
const picker = document.querySelector('.themes');
const toggle = document.querySelector('#theme');
const options = document.querySelector('#theme-options');
const choices = [...options.querySelectorAll('button')];
const icon = document.querySelector('link[rel=icon]');
const midnightIcon = icon.href;

function showTheme(theme) {
  root.dataset.theme = theme;
  const active = choices.find(button => button.dataset.choice === theme);
  toggle.querySelector('.theme-name').textContent = active.textContent;
  toggle.setAttribute('aria-label', 'Theme: ' + active.textContent);
  icon.href = theme === 'paper' ? midnightIcon.replace('on-dark-', 'on-light-') : midnightIcon;
  for (const choice of choices) {
    choice.setAttribute('aria-pressed', String(choice === active));
  }
}

function setMenu(open) {
  options.hidden = !open;
  toggle.setAttribute('aria-expanded', String(open));
  if (open) options.querySelector('[aria-pressed=true]').focus();
}

showTheme(root.dataset.theme);
picker.hidden = false;
toggle.addEventListener('click', () => setMenu(options.hidden));
for (const choice of choices) {
  choice.addEventListener('click', () => {
    showTheme(choice.dataset.choice);
    try {
      localStorage.setItem('sweep.theme', choice.dataset.choice);
    } catch { /* The current choice still applies until navigation. */ }
    setMenu(false);
    toggle.focus();
  });
}
picker.addEventListener('keydown', event => {
  if (event.key === 'Escape' && !options.hidden) {
    setMenu(false);
    toggle.focus();
  }
  if (['ArrowUp', 'ArrowDown'].includes(event.key)) {
    event.preventDefault();
    if (options.hidden) setMenu(true);
    else choices.find(button => button !== document.activeElement).focus();
  }
});
picker.addEventListener('focusout', event => {
  if (event.relatedTarget && !picker.contains(event.relatedTarget)) setMenu(false);
});
document.addEventListener('click', event => {
  if (!picker.contains(event.target)) setMenu(false);
});

for (const copy of document.querySelectorAll('.command button')) {
  const code = copy.closest('.command').querySelector('code');
  const label = copy.textContent;
  copy.hidden = false;
  copy.setAttribute('aria-live', 'polite');
  let timer;
  copy.addEventListener('click', async () => {
    clearTimeout(timer);
    try {
      await navigator.clipboard.writeText(code.textContent);
      copy.textContent = 'Copied!';
    } catch {
      const range = document.createRange();
      range.selectNodeContents(code);
      const selection = window.getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      copy.textContent = 'Copy manually';
    }
    timer = setTimeout(() => { copy.textContent = label; }, 3000);
  });
}
