import { test, expect } from '@playwright/test';

async function assertFits(page) {
  const result = await page.evaluate(() => {
    const outside = [];
    const ui = 'a, button, .entry, .name, .size, .status, pre, .path, h1, #details';
    for (const node of document.querySelectorAll(ui)) {
      if (!node.offsetWidth || node.classList.contains('skip-link')) continue;
      const rect = node.getBoundingClientRect();
      if (rect.left < -1 || rect.right > innerWidth + 1 || node.scrollWidth > node.clientWidth + 1) {
        outside.push(node.textContent.trim());
      }
    }
    return { outside, overflow: document.documentElement.scrollWidth - innerWidth };
  });
  expect(result, 'Layout at ' + page.viewportSize().width + 'px').toEqual({ outside: [], overflow: 0 });
}

test('responsive layouts keep the demo and both destinations readable', async ({ page }) => {
  await page.goto('./');
  await page.evaluate(() => document.fonts.ready);
  await expect(page.locator('#rows')).toHaveAttribute('tabindex', '0');
  for (const width of [320, 360, 379, 380, 390, 414, 480, 550, 600, 768, 899, 900, 1000, 1022, 1024, 1280, 1536, 1920, 2560]) {
    await page.setViewportSize({ width, height: width <= 550 ? 844 : 1024 });
    await assertFits(page);
    const sizes = await page.locator('.entry').evaluateAll(entries => entries.map(entry => {
      const name = entry.querySelector('.name');
      return {
        fits: name.offsetHeight <= Math.ceil(parseFloat(getComputedStyle(name).lineHeight)),
        width: entry.querySelector('.bar span').getBoundingClientRect().width,
        text: parseFloat(getComputedStyle(name).fontSize),
      };
    }));
    expect(sizes.every(row => row.fits && row.text >= 15), 'Rows at ' + width).toBe(true);
    expect(sizes[1].width / sizes[0].width).toBeCloseTo(4.6 / 8, 2);
    if (width === 1536) {
      const panel = await page.locator('.terminal').boundingBox();
      expect(Math.abs(panel.x - 762)).toBeLessThan(5);
      expect(Math.abs(panel.y - 171)).toBeLessThan(5);
      const city = await page.locator('.city').boundingBox();
      expect(Math.abs(city.y - 640)).toBeLessThan(5);
      expect(city.width).toBe(1536);
      expect(city.height).toBe(384);
    }
  }
});

test('narrow details, nested paths, long names and nonempty status reflow', async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 700 });
  await page.goto('./');
  await page.evaluate(() => document.fonts.ready);
  await page.getByRole('listbox').focus();
  for (const key of ['Space', 'ArrowUp', 'Enter', 'Space', 'ArrowUp', 'Enter', 'i', 'Escape', 'Escape', 'Escape']) {
    await page.keyboard.press(key);
    await assertFits(page);
  }
  await page.locator('#theme').click();
  await assertFits(page);
  await page.getByRole('button', { name: 'Paper' }).click();
  await assertFits(page);
  await page.goto('./404.html');
  await page.evaluate(() => document.fonts.ready);
  await assertFits(page);
});
test('the cat and apartment fit in the first screen on phones, tablets and laptops', async ({ page }) => {
  await page.goto('./');
  await page.evaluate(() => document.fonts.ready);
  for (const [width, height] of [[390, 844], [768, 1024], [1280, 720], [1366, 768], [1536, 1024], [1920, 1080]]) {
    await page.setViewportSize({ width, height });
    const art = await page.locator('.city').boundingBox();
    // The cat's tail and the terminal in the apartment end above this line.
    expect(art.y + art.height * 0.84, 'City at ' + width).toBeLessThanOrEqual(height);
    expect(art.width).toBe(width);
  }
});
