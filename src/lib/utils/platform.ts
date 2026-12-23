/** Whether this is a phone or tablet, which have no menu bar or windows */
export function isMobile(): boolean {
  if (typeof navigator === 'undefined') return false;
  const { userAgent, maxTouchPoints } = navigator;
  return (
    /android|iphone|ipad/i.test(userAgent) ||
    // iPads claim to be Macs, but Macs don't have touch screens
    (/macintosh/i.test(userAgent) && maxTouchPoints > 1)
  );
}
