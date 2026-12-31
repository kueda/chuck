import { expect, type Locator, type Page, test } from '@playwright/test';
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

const photo = (color: string) =>
  `data:image/svg+xml,${encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="1200">
      <rect width="100%" height="100%" fill="${color}"/></svg>`,
  )}`;

// Gives the first occurrence two photos
async function setupPhotos(page: Page) {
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

  test('keep menus on screen with large text', async ({ page }) => {
    await start(page);
    await openArchive(page);
    for (const fontSize of ['16px', '20px', '24px']) {
      await page.evaluate((size) => {
        document.documentElement.style.fontSize = size;
      }, fontSize);
      for (const width of [320, 360, PHONE.width]) {
        await page.setViewportSize({ ...PHONE, width });
        for (const name of ['Filters', 'More']) {
          const box = await page.getByRole('button', { name }).boundingBox();
          if (!box) throw new Error(`No ${name} button`);
          expect(box.x).toBeGreaterThanOrEqual(0);
          expect(box.x + box.width).toBeLessThanOrEqual(width);
          // It should still be wide enough to tap
          expect(box.width).toBeGreaterThanOrEqual(40);
        }
      }
    }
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

  test("keep an occurrence's properties apart", async ({ page }) => {
    const [occurrence, ...others] = mockSearchResult.results;
    await setupMockTauri(page, {
      searchResult: {
        ...mockSearchResult,
        results: [
          {
            ...occurrence,
            coordinateUncertaintyInMeters: '41',
            verbatimLocality: 'https://example.com/a-long-link-with-no-spaces',
          },
          ...others,
        ],
      },
    });
    await page.goto('/');
    await waitForAppReady(page);
    await openArchive(page);
    await card(page).click();
    const drawer = page.getByTestId('occurrence-drawer');
    await drawer.getByText('All Fields').click();
    const label = drawer.locator('dt', {
      hasText: /^coordinateUncertaintyInMeters$/,
    });
    await expect(label).toHaveCount(2);

    for (const width of [320, PHONE.width]) {
      await page.setViewportSize({ ...PHONE, width });
      const overflowing = await drawer
        .locator('dl.grid')
        .locator('dt, dd')
        .evaluateAll((elements) =>
          elements
            .filter((element) => element.scrollWidth > element.clientWidth)
            .map((element) => element.textContent),
        );
      expect(overflowing).toEqual([]);

      // Labels should only wrap between words
      const lines = await label.first().evaluate((element) => {
        const lines = new Map<number, string>();
        const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
        while (walker.nextNode()) {
          const text = walker.currentNode as Text;
          for (let i = 0; i < text.length; i++) {
            const range = document.createRange();
            range.setStart(text, i);
            range.setEnd(text, i + 1);
            const top = Math.round(range.getBoundingClientRect().top);
            lines.set(top, (lines.get(top) ?? '') + text.data[i]);
          }
        }
        return [...lines.values()];
      });
      expect(lines.length).toBeGreaterThan(1);
      expect(lines.slice(1).filter((line) => !/^[A-Z]/.test(line))).toEqual([]);
    }

    // Abbreviations are one word
    await expect(
      drawer.locator('dt', { hasText: /^occurrenceID$/ }).locator('wbr'),
    ).toHaveCount(1);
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
    await setupPhotos(page);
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

  test('are in two columns in an occurrence', async ({ page }) => {
    // They're hidden behind the photo that's open
    const photos = page
      .getByTestId('occurrence-drawer')
      .getByRole('button', { name: 'Photo', includeHidden: true });
    await expect(photos).toHaveCount(2);
    for (const width of [320, 360, PHONE.width, 430]) {
      await page.setViewportSize({ ...PHONE, width });
      await expect(async () => {
        const first = await photos.first().boundingBox();
        const second = await photos.last().boundingBox();
        if (!first || !second) throw new Error('No photos');
        expect(second.y).toBe(first.y);
        expect(second.x).toBeGreaterThan(first.x + first.width);
        expect(second.x + second.width).toBeCloseTo(width - first.x, 0);
      }).toPass({ timeout: 3000 });
    }
  });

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

  test('still fit after turning the phone', async ({ page }) => {
    const height = async () =>
      (await page.getByAltText('Full size').boundingBox())?.height ?? 0;
    await expect.poll(() => width(page)).toBeLessThanOrEqual(PHONE.width);
    await page.setViewportSize({ width: PHONE.height, height: PHONE.width });
    await expect.poll(height).toBeCloseTo(PHONE.width * 0.95, 0);
    await page.setViewportSize(PHONE);
    await expect.poll(() => width(page)).toBeCloseTo(PHONE.width * 0.95, 0);
    await expect(page.getByTitle('Zoom out (-)')).toBeDisabled();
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

test.describe('Files opened from other apps', () => {
  test.use({ viewport: PHONE, hasTouch: true, userAgent: IPHONE_UA });

  const openFile = (path: string) =>
    (window as unknown as MockFiles).__MOCK_TAURI__.openFile(path);
  const openedPaths = (page: Page) =>
    page.evaluate(
      () => (window as unknown as MockFiles).__MOCK_TAURI__.openedPaths,
    );

  test('open whether or not Chuck is already running', async ({ page }) => {
    await setupMockTauri(page);
    // The system can say which file to open before the page has loaded
    await page.addInitScript(openFile, 'content://files/1');
    await page.goto('/');
    await expect(card(page)).toBeVisible();
    expect(await openedPaths(page)).toEqual(['content://files/1']);

    await page.evaluate(openFile, 'content://files/2');
    await expect
      .poll(() => openedPaths(page))
      .toEqual(['content://files/1', 'content://files/2']);
  });
});

test.describe('Notches and status bars', () => {
  test.use({ hasTouch: true, userAgent: IPHONE_UA });

  for (const { name, viewport, insets } of [
    {
      name: 'iPhone',
      viewport: PHONE,
      insets: { top: 47, right: 0, bottom: 34, left: 0 },
    },
    {
      name: 'sideways iPhone',
      viewport: { width: PHONE.height, height: PHONE.width },
      insets: { top: 0, right: 47, bottom: 21, left: 47 },
    },
    {
      name: 'iPad',
      viewport: { width: 820, height: 1180 },
      insets: { top: 24, right: 0, bottom: 20, left: 0 },
    },
  ]) {
    test(`do not cover controls on an ${name}`, async ({ page }) => {
      await page.setViewportSize(viewport);
      await setupPhotos(page);
      await page.goto('/');
      await waitForAppReady(page);
      await openArchive(page);
      await page.evaluate((insets) => {
        for (const [side, size] of Object.entries(insets))
          document.documentElement.style.setProperty(
            `--safe-${side}`,
            `${size}px`,
          );
      }, insets);

      const expectClear = async (locator: Locator) => {
        await expect(async () => {
          const box = await locator.boundingBox();
          if (!box) throw new Error('Not visible');
          expect(box.x).toBeGreaterThanOrEqual(insets.left);
          expect(box.y).toBeGreaterThanOrEqual(insets.top);
          expect(box.x + box.width).toBeLessThanOrEqual(
            viewport.width - insets.right,
          );
          expect(box.y + box.height).toBeLessThanOrEqual(
            viewport.height - insets.bottom,
          );
        }).toPass({ timeout: 3000 });
      };

      const filters = page.getByRole('button', { name: 'Filters' });
      if (await filters.isVisible()) {
        await expectClear(filters);
        await filters.click();
        await expectClear(page.getByRole('button', { name: /^Sort/ }));
        const done = page.getByRole('button', { name: /^Show .*occurrences$/ });
        await expectClear(done);
        await done.click();
      } else {
        await expectClear(page.getByRole('button', { name: /^Sort/ }));
      }
      await expectClear(page.getByRole('button', { name: 'More' }));

      await page.getByRole('button', { name: 'More' }).click();
      await page.getByRole('menuitem', { name: 'Archive Metadata' }).click();
      const back = page.getByRole('button', { name: 'Back' });
      await expectClear(back);
      await back.click();

      await card(page).click();
      const drawer = page.getByTestId('occurrence-drawer');
      await expectClear(drawer.getByRole('button', { name: 'Close' }));
      await drawer.getByRole('button', { name: 'Photo' }).first().click();
      await expectClear(page.getByLabel('Reset zoom'));
      await expectClear(page.getByLabel('Previous photo'));
      await expectClear(page.getByLabel('Next photo'));
      await expectClear(page.getByText(/^Zoom:/));
      const viewer = page.locator('[role="dialog"]').last();
      await expectClear(viewer.locator('button', { hasText: 'Close' }));
    });
  }
});

interface MockFiles {
  __MOCK_TAURI__: { openFile: (path: string) => void; openedPaths: string[] };
}

interface MockLocation {
  __MOCK_LOCATION__: {
    current: { location: string; coarseLocation: string };
    answer: { location: string; coarseLocation: string };
    requests: number;
  };
  __MOCK_TAURI__: {
    locationWatcherCount: () => number;
    moveTo: (lat: number, lng: number, accuracy: number) => void;
  };
}

test.describe('My location', () => {
  test.use({ viewport: PHONE, hasTouch: true, userAgent: IPHONE_UA });

  const dot = (page: Page) => page.locator('.maplibregl-user-location-dot');
  const locate = (page: Page) =>
    page.getByRole('button', { name: 'My location' });
  const watchers = (page: Page) =>
    page.evaluate(() =>
      (window as unknown as MockLocation).__MOCK_TAURI__.locationWatcherCount(),
    );
  const moveTo = (page: Page, lat: number, lng: number, accuracy = 20) =>
    page.evaluate(
      ([lat, lng, accuracy]) =>
        (window as unknown as MockLocation).__MOCK_TAURI__.moveTo(
          lat,
          lng,
          accuracy,
        ),
      [lat, lng, accuracy],
    );

  async function expectDotCentered(page: Page) {
    const map = await page.locator('.maplibregl-canvas').boundingBox();
    if (!map) throw new Error('No map');
    await expect(async () => {
      const box = await dot(page).boundingBox();
      if (!box) throw new Error('No dot');
      const x = box.x + box.width / 2 - (map.x + map.width / 2);
      const y = box.y + box.height / 2 - (map.y + map.height / 2);
      expect(Math.hypot(x, y)).toBeLessThan(5);
    }).toPass({ timeout: 10_000 });
  }

  test.beforeEach(async ({ page }) => {
    await start(page);
    await openArchive(page);
    await page
      .getByLabel('Occurrences')
      .locator('input[type="radio"][value="map"]')
      .click({ force: true });
    await expect(locate(page)).toBeVisible();
  });

  test('is only requested when asked for', async ({ page }) => {
    expect(await watchers(page)).toBe(0);
    await locate(page).click();
    await expect.poll(() => watchers(page)).toBe(1);
    await expect(dot(page)).toBeHidden();
  });

  test('centers the map, then lets it move', async ({ page }) => {
    await locate(page).click();
    await expect.poll(() => watchers(page)).toBe(1);
    await moveTo(page, 37.8, -122.4);
    await expect(dot(page)).toBeVisible();
    await expectDotCentered(page);

    // Following would make it hard to look at anything else
    const before = await dot(page).boundingBox();
    await moveTo(page, 37.803, -122.4);
    await expect
      .poll(async () => (await dot(page).boundingBox())?.y)
      .toBeLessThan((before?.y ?? 0) - 10);

    await locate(page).click();
    await expectDotCentered(page);
    expect(await watchers(page)).toBe(1);
  });

  test('stops being watched when leaving the map', async ({ page }) => {
    await locate(page).click();
    await expect.poll(() => watchers(page)).toBe(1);
    await page
      .getByLabel('Occurrences')
      .locator('input[type="radio"][value="cards"]')
      .click({ force: true });
    await expect.poll(() => watchers(page)).toBe(0);
  });

  test('can be approximate without asking again', async ({ page }) => {
    await page.evaluate(() => {
      (window as unknown as MockLocation).__MOCK_LOCATION__.current = {
        location: 'prompt',
        coarseLocation: 'granted',
      };
    });
    await locate(page).click();
    await expect.poll(() => watchers(page)).toBe(1);
    const requests = await page.evaluate(
      () => (window as unknown as MockLocation).__MOCK_LOCATION__.requests,
    );
    expect(requests).toBe(0);
  });

  test('explains when permission is denied', async ({ page }) => {
    await page.evaluate(() => {
      (window as unknown as MockLocation).__MOCK_LOCATION__.answer = {
        location: 'denied',
        coarseLocation: 'denied',
      };
    });
    await locate(page).click();
    await expect(page.getByRole('alert')).toContainText('Settings');
    expect(await watchers(page)).toBe(0);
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
    await page
      .getByLabel('Occurrences')
      .locator('input[type="radio"][value="map"]')
      .click({ force: true });
    await expect(page.getByTitle('Draw bounding box')).toBeVisible();
    await expect(
      page.getByRole('button', { name: 'My location' }),
    ).toBeHidden();
  });
});
