import { afterEach, describe, expect, it, vi } from 'vitest';
import { isMobile } from './platform';

const MAC = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1';

describe('isMobile', () => {
  afterEach(() => vi.unstubAllGlobals());

  it.each([
    [
      'iPhone',
      'Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X)',
      5,
      true,
    ],
    ['Android', 'Mozilla/5.0 (Linux; Android 16; Pixel 9)', 5, true],
    ['iPad', MAC, 5, true],
    ['Mac', MAC, 0, false],
    ['Windows', 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)', 10, false],
    ['Linux', 'Mozilla/5.0 (X11; Linux x86_64)', 0, false],
  ])('%s', (_, userAgent, maxTouchPoints, expected) => {
    vi.stubGlobal('navigator', { userAgent, maxTouchPoints });
    expect(isMobile()).toBe(expected);
  });
});
