import { test, expect } from '@playwright/test';

async function choose(page, theme) {
  await page.getByRole('button', { name: /^Theme:/ }).click();
  await page.getByRole('button', { name: theme, exact: true }).click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', theme.toLowerCase());
}

test('keyboard journey, overlapping marks, theme changes and reload', async ({ page }) => {
  const list = page.getByRole('listbox');
  const status = page.getByRole('status');
  const active = list.locator('.current');
  const details = page.getByRole('region', { name: 'Entry details' });
  const keys = async (...sequence) => {
    for (const key of sequence) await page.keyboard.press(key);
  };
  await page.goto('./');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'midnight');
  await expect(active).toContainText('node_modules/');
  await page.getByRole('link', { name: 'Quick start' }).focus();
  await keys('Tab');
  await expect(list).toBeFocused();
  await expect(active).toHaveCSS('outline-style', 'solid');

  await keys('i');
  await expect(details).toBeFocused();
  await expect(details).toContainText('Recognized · Installed Node.js dependencies');
  await expect(details).toContainText('.package-lock.json');
  await keys('Escape', 'ArrowUp', 'i');
  await expect(details).toContainText('Rust build output');
  await expect(details).toContainText('Cargo.toml');
  await expect(details).toContainText('CACHEDIR.TAG');
  await keys('Escape', 'Space');
  await expect(status).toContainText('8.0 GB allocated');
  await keys('Space');
  await expect(status).toHaveText('2 marked · 12.6 GB allocated');
  await expect(status).toMatchAriaSnapshot('- status: 2 marked · 12.6 GB allocated');
  await keys('ArrowUp', 'ArrowUp', 'Enter');
  await expect(active).toHaveAccessibleName(/debug.*Included in marked folder/);
  await keys('Space');
  await expect(status).toHaveText('3 marked · 12.6 GB allocated · 1 nested');
  await expect(status).toHaveAttribute('aria-atomic', 'true');
  await expect(list.getByRole('option', { selected: true })).toContainText('debug/');
  await expect(active).toContainText('release/');
  await keys('i');
  await expect(details).toHaveCSS('outline-style', 'solid');
  const outlineBottom = await details.evaluate(panel => {
    const style = getComputedStyle(panel);
    return panel.getBoundingClientRect().bottom + parseFloat(style.outlineWidth) + parseFloat(style.outlineOffset);
  });
  expect(outlineBottom).toBeLessThan((await status.boundingBox()).y);
  await keys('Escape');
  await choose(page, 'Paper');
  await expect(active).toContainText('release/');
  await expect(status).toHaveText('3 marked · 12.6 GB allocated · 1 nested');
  await list.focus();
  await keys('ArrowLeft', 'Space');
  await expect(status).toHaveText('2 marked · 10.2 GB allocated');
  await expect(list.getByRole('option').first()).toHaveAccessibleName(/Contains marks/);
  await keys('Tab');
  await expect(list).not.toBeFocused();
  await page.getByRole('button', { name: 'Reset' }).click();
  await expect(active).toContainText('node_modules/');
  await expect(status).toBeEmpty();
  await expect(list.getByRole('option', { selected: true })).toHaveCount(0);
  await page.reload();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'paper');
  await expect(page.locator('#theme')).toHaveAccessibleName('Theme: Paper');
  await choose(page, 'Midnight');
});

test('incomplete observation, unknown entry, file details and Escape', async ({ page }) => {
  await page.goto('./');
  const list = page.getByRole('listbox');
  const active = list.locator('.current');
  const info = page.locator('#details');
  await list.focus();
  await list.press('ArrowDown');
  await expect(active).toHaveAccessibleName(/≥ 2.6 GB.*Incomplete/);
  await list.press('i');
  await expect(info).toHaveAccessibleDescription(/Incomplete.*could not read private/);
  await info.press('Escape');
  await list.press('Enter');
  await list.press('ArrowDown');
  await list.press('Enter');
  await expect(info).toContainText('previews.db');
  await info.press('Escape');
  await list.press('ArrowDown');
  await list.press('Space');
  await expect(page.getByRole('status')).toContainText('Unknown');
  await list.press('Enter');
  await expect(info).toContainText('Permission denied');
  await info.press('Escape');
  await list.press('Escape');
  await expect(active).toContainText('.cache/');
  await list.press('Space');
  await expect(page.getByRole('status')).toHaveText('2 marked · ≥ 2.6 GB allocated · 1 nested');
});

test('demo shortcuts have no effect outside the explorer', async ({ page }) => {
  await page.goto('./');
  await page.locator('.pitch .cta').focus();
  await page.keyboard.press('i');
  await page.keyboard.press('ArrowUp');
  await page.keyboard.press('Space');
  await expect(page.locator('.current')).toContainText('node_modules/');
  await expect(page.getByRole('status')).toBeEmpty();
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(0);
  await page.locator('[data-example=explore]').click();
  await expect(page.locator('.current')).toContainText('target/');
  await expect(page.getByRole('listbox')).toBeFocused();
});

test.describe('touch', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
  test('touch-only visitors can operate the entire sample', async ({ page }) => {
    await page.goto('./');
    const tap = name => page.getByRole('button', { name, exact: true }).tap();
    await tap('Move up');
    await tap('mark');
    await tap('mark');
    await expect(page.getByRole('status')).toContainText('12.6 GB');
    await page.getByRole('option', { name: /target\// }).tap();
    await tap('open');
    await tap('mark');
    await expect(page.getByRole('status')).toHaveText('3 marked · 12.6 GB allocated · 1 nested');
    await tap('details');
    await expect(page.locator('#details')).toContainText('release/');
    await tap('Esc back');
    await tap('Move up');
    await tap('unmark');
    await expect(page.getByRole('status')).toHaveText('2 marked · 12.6 GB allocated');
    await page.locator('[data-action="back"]').tap();
    await tap('Move down');
    await expect(page.locator('.current')).toContainText('node_modules/');
    await tap('Theme: Midnight');
    await tap('Paper');
    await expect(page.getByRole('status')).toContainText('12.6 GB');
    await tap('Reset');
    await expect(page.getByRole('status')).toBeEmpty();
  });
});
test('pointer selection, opening the active row and returning to its parent', async ({ page }) => {
  await page.goto('./');
  const selected = page.locator('.current');
  const row = page.getByRole('option', { name: /target\// });
  await row.click();
  await expect(selected).toContainText('target/');
  await row.click();
  await expect(selected).toContainText('debug/');
  await page.locator('[data-action=details]').click();
  await expect(page.locator('#details')).toHaveAccessibleDescription(/debug\/ Allocated · 5.6 GB/);
  await page.locator('[data-action=back]').click();
  await page.locator('[data-action=back]').click();
  await expect(selected).toContainText('target/');
});
