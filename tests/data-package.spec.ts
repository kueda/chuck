import { expect, test } from '@playwright/test';
import { mockArchive } from './fixtures/archive-data';
import { openArchive, setupMockTauri, waitForAppReady } from './helpers/setup';

const dataPackage = JSON.stringify({
  profile: 'https://rs.tdwg.org/dwc-dp/1.0/dwc-dp-profile.json',
  resources: [
    {
      name: 'occurrence',
      path: 'occurrence.csv',
      schema: { fields: [{ name: 'occurrence_pk' }] },
    },
  ],
});

test.describe('Darwin Core Data Packages', () => {
  test('only offers DwC-A export for DwC-A', async ({ page }) => {
    await setupMockTauri(page);
    await page.goto('/');
    await waitForAppReady(page);
    await openArchive(page);
    await page.getByRole('button', { name: 'Export' }).click();
    await expect(page.getByRole('menuitem', { name: 'CSV' })).toBeVisible();
    await expect(page.getByRole('menuitem', { name: 'DwC-A' })).toBeVisible();
  });

  test('does not offer DwC-A export for a data package', async ({ page }) => {
    await setupMockTauri(page, {
      archive: { ...mockArchive, format: 'dwcdp' },
      dataPackage,
    });
    await page.goto('/');
    await waitForAppReady(page);
    await openArchive(page);
    await page.getByRole('button', { name: 'Export' }).click();
    await expect(page.getByRole('menuitem', { name: 'CSV' })).toBeVisible();
    await expect(page.getByRole('menuitem', { name: 'DwC-A' })).toBeHidden();
  });

  test('shows datapackage.json in the metadata viewer', async ({ page }) => {
    await setupMockTauri(page, {
      archive: { ...mockArchive, format: 'dwcdp' },
      dataPackage,
    });
    await page.goto('/');
    await waitForAppReady(page);
    await openArchive(page);
    await page.goto('/metadata');

    await page.getByRole('tab', { name: 'datapackage.json' }).click();
    await expect(
      page.getByRole('heading', { name: 'occurrence' }),
    ).toBeVisible();
    await expect(page.getByText('occurrence_pk')).toBeVisible();

    await page.getByText('View Source').click();
    await expect(page.getByText('"path": "occurrence.csv"')).toBeVisible();
  });
});
