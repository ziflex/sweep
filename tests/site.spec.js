import { test, expect } from '@playwright/test';
import AxeBuilder from '@axe-core/playwright';

const mounts = [
  'http://127.0.0.1:4173/sweep/', // the website branch root
  'http://127.0.0.1:4174/',
  'http://127.0.0.1:4175/sweep/',
];

async function ready(page) {
  await page.evaluate(() => document.fonts.ready);
  await expect(page.locator('#rows')).toHaveAttribute('tabindex', '0');
}

for (const mount of mounts) {
  test('navigation, local assets and nested 404 at ' + mount, async ({ page }) => {
    const problems = [];
    page.on('pageerror', error => problems.push(error.message));
    page.on('requestfailed', request => problems.push(request.url()));
    page.on('response', response => {
      const isMissingPage = response.url() === mount + 'missing/route' && response.status() === 404;
      if (!isMissingPage && !response.ok()) problems.push(response.url() + ' ' + response.status());
      if (!response.url().startsWith(mount)) problems.push('Unexpected request ' + response.url());
    });
    const home = await page.goto(mount);
    expect(await home.text()).not.toMatch(/\{\{\w+\}\}/);
    await ready(page);
    await expect(page.locator('.masthead')).toHaveCSS('display', 'flex');
    await expect(page.locator('.city')).toHaveCSS('background-image', /midnight\.webp/);
    const fonts = await page.evaluate(async () => {
      await document.fonts.ready;
      return [...document.fonts].filter(font => font.status === 'loaded').map(font => font.family.replaceAll('"', ''));
    });
    expect(fonts).toEqual(expect.arrayContaining(['Figtree', 'Montserrat', 'Noto Sans Mono']));
    const broken = await page.locator('a').evaluateAll(links => links.map(a => a.getAttribute('href'))
      .filter(href => !href || (href.startsWith('#') && !document.getElementById(href.slice(1)))));
    expect(broken).toEqual([]);
    await expect(page.getByRole('link', { name: 'Docs' })).toHaveAttribute('href', /ziflex\/sweep\/blob\/main/);
    await page.locator('.pitch .cta').click();
    await expect(page).toHaveURL(mount + '#install');
    await expect(page.locator('#install')).toBeInViewport();
    await page.locator('.pitch .quick').click();
    await expect(page).toHaveURL(mount + '#quick-start');
    await expect(page.locator('#quick-start')).toBeInViewport();

    await page.locator('#theme').click();
    await page.getByRole('button', { name: 'Paper' }).click();
    const directory = await page.request.get(mount + 'assets');
    expect(directory.status()).toBe(404);
    expect(await directory.text()).toContain('Looks like we swept this one away.');
    const missing = await page.goto(mount + 'missing/route');
    expect(missing.status()).toBe(404);
    expect(await missing.text()).not.toMatch(/\{\{\w+\}\}/);
    await expect(page.locator('h1')).toHaveText('Looks like we swept this one away.');
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'paper');
    await expect(page.locator('.missing-broom')).toHaveCSS('background-image', /on-light-96px/);
    await page.getByRole('link', { name: 'Back to Sweep' }).click();
    await expect(page).toHaveURL(mount);
    await ready(page);
    expect(problems).toEqual([]);
  });

  test('content works with JavaScript off at ' + mount, async ({ browser }) => {
    const page = await browser.newPage({ javaScriptEnabled: false, viewport: { width: 320, height: 750 } });
    await page.goto(mount);
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('Where did my disk space go?');
    await expect(page.locator('.entry')).toHaveCount(6);
    await expect(page.locator('#path')).toHaveText('~/Developer/demo');
    await expect(page.locator('.current')).toContainText('node_modules/');
    await expect(page.locator('.terminal')).toHaveCSS('border-top-style', 'solid');
    await expect(page.locator('button:visible')).toHaveCount(0);
    await expect(page.locator('header a')).toHaveCount(3);
    await page.locator('.cta').click();
    await expect(page.locator('#install')).toBeInViewport();
    await expect(page.locator('.steps')).toContainText('Apple silicon Mac');
    await expect(page.locator('.command').first()).toContainText('cargo install --locked --path .');
    await page.locator('.quick').click();
    await expect(page.locator('#quick-start')).toBeInViewport();
    await expect(page.locator('.command').last()).toContainText('sweep explore .');
    await page.goto(mount + 'x/y');
    await page.getByRole('link', { name: 'Back to Sweep' }).click();
    await expect(page).toHaveURL(mount);
    await page.close();
  });
}

test('the static sample matches the interactive explorer after reset', async ({ page }) => {
  await page.goto('./');
  await ready(page);
  const snapshot = () => page.locator('#rows').evaluate(list =>
    list.innerHTML.trim().replace(/>\s+</g, '><'));
  const entries = await snapshot();
  const path = await page.locator('#path').textContent();
  await page.getByRole('listbox').press('Enter');
  await expect(page.locator('#path')).not.toHaveText(path);
  await page.getByRole('button', { name: 'Reset' }).click();
  await expect(page.locator('#path')).toHaveText(path);
  expect(await snapshot()).toBe(entries);
});

test('copy feedback reflects success and clipboard denial', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.goto('./');
  for (const box of await page.locator('.command').all()) {
    await box.getByRole('button').click();
    await expect(box.getByRole('button')).toHaveText('Copied!');
    const command = await box.locator('code').textContent();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toEqual(command);
  }
  await page.evaluate(() => Object.defineProperty(navigator, 'clipboard', { value: undefined }));
  const first = page.locator('.command').first();
  await first.getByRole('button').click();
  await expect(first.getByRole('button')).toHaveText('Copy manually');
  expect(await page.evaluate(() => getSelection().toString())).toEqual(await first.locator('code').textContent());
});

test('only the chosen city loads, including the first paint after a saved choice', async ({ page }) => {
  const cities = [];
  page.on('request', request => {
    if (request.url().includes('/city/')) cities.push(new URL(request.url()).pathname);
  });
  await page.goto('./');
  await ready(page);
  expect(cities).toEqual(['/sweep/assets/city/midnight.webp']);
  await page.locator('#theme').click();
  await page.getByRole('button', { name: 'Paper' }).click();
  await expect(page.locator('.city')).toHaveCSS('background-image', /paper.webp/);
  await expect(page.locator('.logo')).toHaveCSS('background-image', /on-light/);
  await expect.poll(() => cities.length).toBe(2);
  cities.length = 0;
  await page.route('**/*', route => route.continue()); // Disable the HTTP cache for this navigation.
  await page.reload();
  await ready(page);
  expect(cities).toEqual(['/sweep/assets/city/paper.webp']);
});

test('blocked storage does not break themes or the demo', async ({ page }) => {
  await page.addInitScript(() => Object.defineProperty(window, 'localStorage', {
    get() { throw new Error('Storage disabled'); },
  }));
  await page.goto('./');
  await page.locator('#theme').click();
  await page.getByRole('button', { name: 'Paper' }).click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'paper');
  await page.getByRole('listbox').press('Space');
  await expect(page.getByRole('status')).toContainText('4.6 GB');
});

test('reduced motion, keyboard theme choice and WCAG A/AA checks', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.goto('./');
  await ready(page);
  expect(await page.locator('.city').evaluate(el => getComputedStyle(el, '::after').animationName)).toBe('none');
  async function audit() {
    const { violations } = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa']).analyze();
    expect(violations.map(({ id, nodes }) => [id, nodes.map(node => node.target)])).toEqual([]);
  }
  await audit();
  const trigger = page.locator('#theme');
  await trigger.press('Enter');
  await page.keyboard.press('Escape');
  await expect(trigger).toBeFocused();
  await trigger.press('Enter');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await expect(trigger).toHaveAccessibleName('Theme: Paper');
  await page.setViewportSize({ width: 390, height: 844 });
  await audit();
  const list = page.getByRole('listbox');
  await list.press('Space');
  await list.press('ArrowUp');
  await audit();
  await list.press('i');
  await audit();
  await page.goto('./404.html');
  await audit();
});
test('a saved theme and the hero layout are ready before the browser modules finish loading', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('sweep.theme', 'paper'));
  const { promise, resolve } = Promise.withResolvers();
  await page.route('**/*.js', async route => {
    await promise;
    await route.continue();
  });
  await page.goto('./', { waitUntil: 'commit' });
  const city = page.locator('.city');
  await city.waitFor();
  await page.evaluate(() => document.fonts.ready);
  const before = await city.boundingBox();
  await expect(city).toHaveCSS('background-image', /paper.webp/);
  await expect(page.locator('#theme')).toBeHidden();
  resolve();
  await ready(page);
  await expect(page.locator('#theme')).toBeVisible();
  expect(await city.boundingBox()).toEqual(before);
});
