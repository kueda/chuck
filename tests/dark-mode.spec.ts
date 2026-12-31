import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, type Page, test } from '@playwright/test';
import { mockArchive } from './fixtures/archive-data';
import { expectLegible } from './helpers/legibility';
import { openArchive, setupMockTauri, switchToView } from './helpers/setup';

const EML = readFileSync(
  join(dirname(fileURLToPath(import.meta.url)), 'fixtures', 'eml.xml'),
  'utf-8',
);

const IPHONE_UA =
  'Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) AppleWebKit/605.1.15';

async function openFilters(page: Page) {
  const filters = page.locator('#Filters');
  for (const trigger of await filters
    .locator('[data-part="item-trigger"]')
    .all()) {
    if ((await trigger.getAttribute('aria-expanded')) !== 'true') {
      await trigger.click();
    }
  }
  await filters
    .getByLabel(/ minimum$/)
    .first()
    .fill('1');
}

test.describe('Dark mode', () => {
  test.use({ colorScheme: 'dark' });

  test.beforeEach(async ({ page }) => {
    await setupMockTauri(page, {
      archive: {
        ...mockArchive,
        availableColumns: [
          ...mockArchive.availableColumns,
          'coordinateUncertaintyInMeters',
        ],
      },
      eml: EML,
    });
    await page.goto('/');
    await expectLegible(page);
    await openArchive(page);
  });

  for (const view of ['table', 'cards', 'map']) {
    test(`occurrences are legible in the ${view} view`, async ({ page }) => {
      await switchToView(page, view);
      await expect(
        page.getByRole('radio', { name: view }).first(),
      ).toBeChecked();
      await expectLegible(page);
    });
  }

  test('a table row is legible under the pointer', async ({ page }) => {
    await switchToView(page, 'table');
    await page.locator('.occurrence-row').first().hover();
    await expectLegible(page);
    await page.locator('.table-header-cell').nth(1).hover();
    await expectLegible(page);
  });

  test('filters are legible', async ({ page }) => {
    await openFilters(page);
    await expectLegible(page);
  });

  test('groups are legible', async ({ page }) => {
    await page.getByRole('tab', { name: 'Groups' }).click();
    const groups = page.getByRole('tabpanel', { name: 'Groups' });
    await groups.locator('select').first().selectOption('scientificName');
    for (const view of ['table', 'cards', 'rows']) {
      await groups
        .locator(`input[type="radio"][value="${view}"]`)
        .click({ force: true });
      await expectLegible(page);
    }
  });

  test('an occurrence is legible', async ({ page }) => {
    await switchToView(page, 'table');
    const row = page.locator('.occurrence-row').first();
    // Rows do nothing when clicked until they've loaded
    await expect(row).toContainText('TEST-001');
    await row.click();
    const drawer = page.getByTestId('occurrence-drawer');
    await expect(drawer).toBeVisible();
    await expect(drawer.getByText('Loading...')).toBeHidden();
    // Most of the text here is small, so WCAG asks for more contrast
    await expectLegible(page, drawer, 4.5);
  });

  test('metadata is legible', async ({ page }) => {
    await page.goto('/metadata');
    for (const tab of ['meta.xml', 'eml.xml']) {
      await page.getByRole('tab', { name: tab }).click();
      await expectLegible(page);
    }
  });

  test.describe('on phones', () => {
    test.use({
      viewport: { width: 390, height: 844 },
      hasTouch: true,
      userAgent: IPHONE_UA,
    });

    test('occurrences are legible', async ({ page }) => {
      await expect(page.locator('main .grid button').first()).toBeVisible();
      await expectLegible(page);
    });

    test('filters are legible', async ({ page }) => {
      await page.getByRole('button', { name: 'Filters' }).click();
      await openFilters(page);
      await expectLegible(page);
    });

    for (const item of ['Archive Metadata', 'Offline Basemaps']) {
      test(`${item} is legible`, async ({ page }) => {
        await page.getByRole('button', { name: 'More' }).click();
        await expectLegible(page);
        await page.getByRole('menuitem', { name: item }).click();
        await expect(page.getByRole('heading', { name: item })).toBeVisible();
        await expectLegible(page);
      });
    }
  });
});
