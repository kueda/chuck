import { existsSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { buildMapStyle } from './mapStyle';

describe('buildMapStyle', () => {
  // MapLibre won't draw a tile at all if it can't load the fonts its labels
  // need, so a remote font means a blank map offline
  it('uses bundled fonts and icons for offline basemaps', () => {
    const { glyphs, sprite, layers } = buildMapStyle(true);
    const bundled = (url: unknown) => {
      const { origin, pathname } = new URL(url as string);
      expect(origin).toBe(window.location.origin);
      return `static${decodeURIComponent(pathname)}`;
    };

    const fonts = new Set(JSON.stringify(layers).match(/Noto Sans[^"]*/g));
    expect(fonts.size).toBeGreaterThan(0);
    for (const font of fonts) {
      // Every font needs a file for every range, even if it's empty
      for (const range of ['0-255', '8192-8447', '65280-65535']) {
        const path = bundled(glyphs)
          .replace('{fontstack}', font)
          .replace('{range}', range);
        expect(existsSync(path), path).toBe(true);
      }
    }
    for (const suffix of ['.json', '.png', '@2x.json', '@2x.png']) {
      expect(existsSync(`${bundled(sprite)}${suffix}`)).toBe(true);
    }
  });
});
