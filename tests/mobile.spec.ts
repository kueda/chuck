import { expect, type Page, test } from '@playwright/test';
import { mockArchive, mockSearchResult } from './fixtures/archive-data';
import { openArchive, setupMockTauri, waitForAppReady } from './helpers/setup';

const PHONE = { width: 390, height: 844 };
const IPHONE_UA =
  'Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) AppleWebKit/605.1.15';

async function start(page: Page) {
  await setupMockTauri(page);
  await page.goto('/');
  await waitForAppReady(page);
}

async function expectNoSidewaysScroll(page: Page) {
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(overflow).toBeLessThanOrEqual(0);
}

const card = (page: Page) => page.locator('main .grid button').first();

test.describe('Phones', () => {
  test.use({ viewport: PHONE, hasTouch: true, userAgent: IPHONE_UA });

  test('do not offer iNaturalist downloads', async ({ page }) => {
    await start(page);
    await expect(
      page.getByRole('button', { name: 'Open Archive' }),
    ).toBeVisible();
    await expect(
      page.getByRole('button', { name: 'Download From iNaturalist' }),
    ).toBeHidden();
  });

  test('do not offer exports', async ({ page }) => {
    await start(page);
    await openArchive(page);
    await expect(page.getByRole('radio', { name: 'Table' })).toBeAttached();
    await expect(page.getByRole('button', { name: 'Export' })).toBeHidden();
  });

  test('show two columns of cards by default', async ({ page }) => {
    await start(page);
    await openArchive(page);
    await expect(card(page)).toBeVisible();
    const box = await card(page).boundingBox();
    expect(box?.width).toBeGreaterThan(150);
    expect(box?.width).toBeLessThan(200);
    await expectNoSidewaysScroll(page);
  });

  test('keep the view switcher on screen in big archives', async ({ page }) => {
    await setupMockTauri(page, {
      archive: { ...mockArchive, coreCount: 300_000 },
    });
    await page.goto('/');
    await waitForAppReady(page);
    await openArchive(page);
    await expect(card(page)).toBeVisible();
    const switcher = page.locator('main [data-scope="radio-group"]').first();
    const box = await switcher.boundingBox();
    expect((box?.y ?? 0) + (box?.height ?? 0)).toBeLessThan(PHONE.height);
  });

  test('show filters when asked', async ({ page }) => {
    await start(page);
    await openArchive(page);
    const filters = page.locator('#Filters');
    await expect(filters).toBeHidden();
    await page.getByRole('button', { name: 'Filters' }).click();
    await expect(filters).toBeVisible();
    await expectNoSidewaysScroll(page);
    await page.getByRole('button', { name: /^Show .*occurrences$/ }).click();
    await expect(filters).toBeHidden();
  });

  test('fill the screen with an occurrence, and close it on Back', async ({
    page,
  }) => {
    await start(page);
    await openArchive(page);
    await card(page).click();
    const drawer = page.getByTestId('occurrence-drawer');
    await expect(drawer).toBeVisible();
    await expect(async () => {
      const box = await drawer.boundingBox();
      expect(box?.x).toBe(0);
      expect(box?.width).toBe(PHONE.width);
    }).toPass();
    await expectNoSidewaysScroll(page);
    await page.goBack();
    await expect(drawer).toBeHidden();
    await expect(card(page)).toBeVisible();
  });

  test('Back still works after closing an occurrence', async ({ page }) => {
    await start(page);
    await openArchive(page);
    const drawer = page.getByTestId('occurrence-drawer');
    for (let i = 0; i < 2; i++) {
      await card(page).click();
      await expect(drawer).toBeVisible();
      await drawer.getByRole('button', { name: 'Close' }).click();
      await expect(drawer).toBeHidden();
    }
    await page.getByRole('button', { name: 'Filters' }).click();
    await page.goBack();
    await expect(page.locator('#Filters')).toBeHidden();
    await expect(card(page)).toBeVisible();
  });

  test('show metadata and basemaps without losing filters', async ({
    page,
  }) => {
    await start(page);
    await openArchive(page);
    await page.getByRole('button', { name: 'Filters' }).click();
    await page.getByRole('button', { name: /^Sort/ }).click();
    await page.getByLabel('Sort By').selectOption('scientificName');
    await page.getByRole('button', { name: /^Show .*occurrences$/ }).click();

    for (const [item, heading] of [
      ['Archive Metadata', 'Archive Metadata'],
      ['Offline Basemaps', 'Offline Basemaps'],
    ]) {
      await page.getByRole('button', { name: 'More' }).click();
      await page.getByRole('menuitem', { name: item }).click();
      await expect(page.getByRole('heading', { name: heading })).toBeVisible();
      await expectNoSidewaysScroll(page);
      await page.getByRole('button', { name: 'Back' }).click();
      await expect(page.getByRole('heading', { name: heading })).toBeHidden();
    }

    await page.getByRole('button', { name: 'Filters' }).click();
    await expect(page.getByLabel('Sort By')).toHaveValue('scientificName');
  });

  test('can open another archive', async ({ page }) => {
    await start(page);
    await openArchive(page);
    await page.getByRole('button', { name: 'More' }).click();
    await expect(
      page.getByRole('menuitem', { name: 'Open Archive' }),
    ).toBeVisible();
  });
});

test.describe('Photos on phones', () => {
  test.use({ viewport: PHONE, hasTouch: true, userAgent: IPHONE_UA });

  const photo = (color: string) =>
    `data:image/svg+xml,${encodeURIComponent(
      `<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="1200">
        <rect width="100%" height="100%" fill="${color}"/></svg>`,
    )}`;

  // Playwright can tap, but it can't pinch or swipe
  async function touch(
    page: Page,
    type: string,
    points: [number, number][],
    changed = points,
  ) {
    await page.getByLabel('Photo zoom and pan container').evaluate(
      (target, { type, points, changed }) => {
        const event = new Event(type, { bubbles: true, cancelable: true });
        const touches = (list: [number, number][]) =>
          list.map(([clientX, clientY], identifier) => ({
            identifier,
            target,
            clientX,
            clientY,
          }));
        Object.assign(event, {
          touches: touches(points),
          changedTouches: touches(changed),
        });
        target.dispatchEvent(event);
      },
      { type, points, changed },
    );
  }

  test.beforeEach(async ({ page }) => {
    const urls = ['http://photos.test/red', 'http://photos.test/blue'];
    await page.route('http://photos.test/*', (route) =>
      route.fulfill({
        contentType: 'image/svg+xml',
        body: decodeURIComponent(
          photo(route.request().url().split('/').pop() as string).split(',')[1],
        ),
      }),
    );
    const [occurrence, ...others] = mockSearchResult.results;
    await setupMockTauri(page, {
      searchResult: {
        ...mockSearchResult,
        results: [
          {
            ...occurrence,
            multimedia: urls.map((identifier) => ({
              occurrenceID: '1',
              identifier,
              type: 'StillImage',
            })),
          },
          ...others,
        ],
      },
    });
    await page.goto('/');
    await waitForAppReady(page);
    await openArchive(page);
    await card(page).click();
    await page
      .getByTestId('occurrence-drawer')
      .getByRole('button', { name: 'Photo' })
      .first()
      .click();
    await expect(page.getByAltText('Full size')).toBeVisible();
  });

  const width = async (page: Page) =>
    (await page.getByAltText('Full size').boundingBox())?.width ?? 0;

  test('fit the screen', async ({ page }) => {
    await expect(async () => {
      expect(await width(page)).toBeLessThanOrEqual(PHONE.width);
      expect(await width(page)).toBeGreaterThan(PHONE.width * 0.9);
    }).toPass();
  });

  test('zoom by pinching', async ({ page }) => {
    await expect(async () =>
      expect(await width(page)).toBeLessThanOrEqual(PHONE.width),
    ).toPass();
    const before = await width(page);
    await touch(page, 'touchstart', [
      [170, 400],
      [220, 400],
    ]);
    await touch(page, 'touchmove', [
      [120, 400],
      [270, 400],
    ]);
    await touch(page, 'touchend', [], [[120, 400]]);
    await expect(async () =>
      expect(await width(page)).toBeCloseTo(before * 3, 0),
    ).toPass();
  });

  test('change by swiping', async ({ page }) => {
    await expect(page.getByText('1 / 2 photos')).toBeVisible();
    await touch(page, 'touchstart', [[300, 400]]);
    await touch(page, 'touchmove', [[100, 410]]);
    await touch(page, 'touchend', [], [[100, 410]]);
    await expect(page.getByText('2 / 2 photos')).toBeVisible();
    await touch(page, 'touchstart', [[100, 400]]);
    await touch(page, 'touchmove', [[300, 410]]);
    await touch(page, 'touchend', [], [[300, 410]]);
    await expect(page.getByText('1 / 2 photos')).toBeVisible();
  });
});

test.describe('Narrow desktop windows', () => {
  test.use({ viewport: { width: 600, height: 800 } });

  test('can filter and export', async ({ page }) => {
    await start(page);
    await openArchive(page);
    await expect(page.locator('#Filters')).toBeHidden();
    await page.getByRole('button', { name: 'Filters' }).click();
    await expect(page.locator('#Filters')).toBeVisible();
    await page.getByRole('button', { name: /^Show .*occurrences$/ }).click();
    await expect(page.getByRole('button', { name: 'Export' })).toBeVisible();
    // These are in the menu bar
    await expect(page.getByRole('button', { name: 'More' })).toBeHidden();
  });
});
