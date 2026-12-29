import { expect, type Locator, type Page } from '@playwright/test';

/**
 * Describes visible text and icons that are hard to tell from what's behind
 * them. 3 is the lowest contrast WCAG allows for large text and icons.
 */
async function findIllegible(
  root: Locator,
  minContrast = 3,
): Promise<string[]> {
  return root.evaluate((root, minContrast) => {
    type RGBA = [number, number, number, number];
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 1;
    const context = canvas.getContext('2d', { willReadFrequently: true });
    if (!context) throw new Error('No canvas');

    // Colors can be in formats like oklch, so let the browser convert them
    function parse(color: string): RGBA {
      if (!context) throw new Error('No canvas');
      context.clearRect(0, 0, 1, 1);
      context.fillStyle = color;
      context.fillRect(0, 0, 1, 1);
      const [r, g, b, a] = context.getImageData(0, 0, 1, 1).data;
      return [r, g, b, a / 255];
    }

    function over(top: RGBA, bottom: RGBA): RGBA {
      const mix = (i: number) => top[i] * top[3] + bottom[i] * (1 - top[3]);
      return [mix(0), mix(1), mix(2), 1];
    }

    // What's painted behind an element isn't always one of its ancestors, but
    // those are the best guess when it's scrolled out of view or covered
    function elementsBehind(element: Element): Element[] {
      const { left, top, width, height } = element.getBoundingClientRect();
      const stack = document.elementsFromPoint(
        left + width / 2,
        top + height / 2,
      );
      if (stack.includes(element)) return stack.slice(stack.indexOf(element));
      const ancestors: Element[] = [];
      for (let e: Element | null = element; e; e = e.parentElement) {
        ancestors.push(e);
      }
      return ancestors;
    }

    function backgroundOf(element: Element): RGBA {
      const layers: RGBA[] = [];
      for (const e of elementsBehind(element)) {
        layers.push(parse(getComputedStyle(e).backgroundColor));
        if (layers[layers.length - 1][3] === 1) break;
      }
      return layers.reduceRight(
        (bottom, top) => over(top, bottom),
        // Browsers paint this behind the whole page, however small body is
        parse(getComputedStyle(document.body).backgroundColor),
      );
    }

    function luminance([r, g, b]: RGBA): number {
      const [lr, lg, lb] = [r, g, b].map((channel) => {
        const c = channel / 255;
        return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
      });
      return 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
    }

    const illegible = new Set<string>();
    for (const element of root.querySelectorAll('*')) {
      const isIcon = element.tagName.toLowerCase() === 'svg';
      const isField = element.matches(
        'select, input:not([type=hidden], [type=checkbox], [type=radio])',
      );
      const text = [...element.childNodes]
        .filter((node) => node.nodeType === Node.TEXT_NODE)
        .map((node) => node.textContent?.trim())
        .join('');
      if (!isIcon && !isField && !text) continue;
      if (element.matches('option, script, style, :disabled')) continue;
      if (element.closest('.sr-only, .maplibregl-map')) continue;
      if (!element.checkVisibility({ visibilityProperty: true })) continue;
      const box = element.getBoundingClientRect();
      if (box.width <= 1 || box.height <= 1) continue;

      const background = backgroundOf(element);
      const color = over(parse(getComputedStyle(element).color), background);
      const [light, dark] = [luminance(color), luminance(background)].sort(
        (a, b) => b - a,
      );
      const contrast = (light + 0.05) / (dark + 0.05);
      if (contrast < minContrast) {
        const label = text || element.getAttribute('class') || element.tagName;
        illegible.add(`${label.slice(0, 60)} (${contrast.toFixed(1)})`);
      }
    }
    return [...illegible];
  }, minContrast);
}

export async function expectLegible(
  page: Page,
  root = page.locator('body'),
  minContrast = 3,
) {
  // Retries because colors can be partway through a transition
  await expect(async () => {
    expect(await findIllegible(root, minContrast)).toEqual([]);
  }).toPass({ timeout: 3000 });
}
